//! The candidate ledger (`plan/DESK-1101.md` §3-1 FR-1 · FR-2, `plan/impl/DESK-1101-RUN.md` P1-2): one
//! row per market, session and instrument, read by every desk screen that shows candidates — the
//! 후보 page, the brief's 러너 후보 zone and the stock page's candidate block. [`super::ai_selection`]
//! reads the sources and builds the rows; this module holds what it decides with them: each setup's
//! stage and the condition it waits on, the row's lead setup, and the row's reason line.
//!
//! # Stage
//!
//! One per setup of the row (a `candidate_day` setup, or a runner candidate with no card row this
//! session), from the runner's own facts only, the first that holds:
//!
//! | stage | when | the wait (registry owner · code) |
//! |---|---|---|
//! | — `OBSERVE` | no runner record of the setup's candidate · the record closed | `lists` `LISTS_CANDIDATE_GONE` · `LISTS_CANDIDATE_CLOSED{terminal=…}` |
//! | `HELD` | the entry is `ACTIVE` (its lot is open) | `lists` `LISTS_LOT_OPENED` |
//! | `ORDER` | the entry is `ORDER_PENDING` | `lists` `LISTS_ENTRY_ORDER_PENDING` |
//! | `GATE_REFUSED` | the entry is `TRIGGERED` but the planner's gate preview refused it — the signal cannot trade, so the refusal is the fact shown (lead 2026-11-01 on 정민님's leave) | `gate` · `no_trade` — the refusal's condition |
//! | `SIGNAL` | the entry is `TRIGGERED` | `lists` `LISTS_ENTRY_TRIGGERED` |
//! | `OBSERVE` | the record has no scenario yet (`DISCOVERED` · `OBSERVING`) | `lists` `LISTS_NOT_SCENARIO_READY` |
//! | `OBSERVE` | a candidate with no A/B card row this session | `desk` `DESK_GRADE_NOT_ADMITTED` (a C/D name of the session) · `lists` `LISTS_PREVIEW_NOT_COMPUTED` |
//! | `OBSERVE` | the stock grade is not S · A (the package's grade gate refuses it) | `gate` `GATE_STOCK_GRADE_NOT_ADMITTED` |
//! | `AI_REJECT` · `AI_WATCH` | the AI's verdict at the instant (the runner's own `admission`) | `gate` `GATE_AI_NOT_FINAL` |
//! | `GATE_REFUSED` | the planner's gate preview refused it | `gate` · `no_trade` — the refusal's condition, else its §15 reason |
//! | `ENTRY_WAIT` | the entry is `ARMED` | `lists` `LISTS_ARMED_IN_SESSION` · `LISTS_SESSION_PASSED` |
//! | `AI_SELECTED` | the AI's verdict is `FINAL`, the entry waits at `WATCH` | `lists` `LISTS_ENTRY_WATCH` |
//! | `CANDIDATE` | S · A with a scenario, no AI verdict (the review running, not run, or failed — the runner trades it by its rule) | the 후보 page's own cause words ([`super::ai_selection`]) and `LISTS_ENTRY_WATCH` |
//!
//! A gate preview that did not judge (`NOT_PREVIEWED`, none yet) is no refusal: the stage falls
//! through. A refusal for the stock grade or the AI is stated by those rows first.
//!
//! # The lead setup
//!
//! The setup whose numbers the row states (entry, distance, card grade, AI verdict, the group the
//! 후보 page files it under) — the highest [`Stage::rank`], then the AI's final rank, then the card
//! score, then the setup's key. Every screen states the lead's numbers, so one name never shows two.
//!
//! # The reason line
//!
//! A sentence of three parts, joined by ` · `: the setup's name ([`crate::report::select::facts::setup_name`],
//! its head), the card's one or two largest contributions (`강점 …` — each known measure's
//! `f × weight` times its card's share of the score `C = w·S + (1 − w)·P`, the story's share only while
//! it is in force; named by `MEASURE_NAMES` / `STORY_ITEM_NAMES`), and the wait above in the
//! registry's words, with the distance to the entry while the entry still waits. A part that is not
//! known says so (`점수 카드에서 기여를 읽은 항목 없음`, `셋업 카드 없음`); the line is never empty.

use serde_json::{Value, json};

use crate::report::select::facts;

/// The stages, in the pipeline's order (`plan/impl/DESK-1101-RUN.md` P1-2), then the three side
/// stages.
pub const STAGES: [&str; 10] = [
    "OBSERVE",
    "CANDIDATE",
    "AI_SELECTED",
    "ENTRY_WAIT",
    "SIGNAL",
    "ORDER",
    "HELD",
    "AI_WATCH",
    "AI_REJECT",
    "GATE_REFUSED",
];

/// A setup's (and so a row's) stage (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Observe,
    Candidate,
    AiSelected,
    EntryWait,
    Signal,
    Order,
    Held,
    AiWatch,
    AiReject,
    GateRefused,
}

impl Stage {
    /// Every stage, in [`STAGES`] order.
    pub const ALL: [Stage; 10] = [
        Stage::Observe,
        Stage::Candidate,
        Stage::AiSelected,
        Stage::EntryWait,
        Stage::Signal,
        Stage::Order,
        Stage::Held,
        Stage::AiWatch,
        Stage::AiReject,
        Stage::GateRefused,
    ];

    /// The wire spelling ([`STAGES`]).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Stage::Observe => "OBSERVE",
            Stage::Candidate => "CANDIDATE",
            Stage::AiSelected => "AI_SELECTED",
            Stage::EntryWait => "ENTRY_WAIT",
            Stage::Signal => "SIGNAL",
            Stage::Order => "ORDER",
            Stage::Held => "HELD",
            Stage::AiWatch => "AI_WATCH",
            Stage::AiReject => "AI_REJECT",
            Stage::GateRefused => "GATE_REFUSED",
        }
    }

    /// The stage of a wire spelling.
    #[must_use]
    pub fn of_code(code: &str) -> Option<Stage> {
        Stage::ALL.into_iter().find(|s| s.code() == code)
    }

    /// How far along the setup is — the lead setup and the rows' order take the highest: a side
    /// stage ranks where its candidate stopped (a gate refusal after the AI's pick, the AI's
    /// watch and reject under a candidate still waiting for it).
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Stage::Held => 9,
            Stage::Order => 8,
            Stage::Signal => 7,
            Stage::EntryWait => 6,
            Stage::AiSelected => 5,
            Stage::GateRefused => 4,
            Stage::Candidate => 3,
            Stage::AiWatch => 2,
            Stage::AiReject => 1,
            Stage::Observe => 0,
        }
    }

    /// Whether the entry still waits for its price (the reason line states the distance then).
    #[must_use]
    pub const fn waits_for_price(self) -> bool {
        matches!(
            self,
            Stage::Candidate | Stage::AiSelected | Stage::EntryWait | Stage::GateRefused
        )
    }
}

/// What a setup waits on: the registry's code (or the 후보 page's own cause code — owner
/// `ai_selection`) and its words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    /// The registry owner of `code`, or `ai_selection` for the 후보 page's own cause codes.
    pub owner: &'static str,
    /// The code (a registry code's text form, arguments included).
    pub code: String,
    /// The words the line shows.
    pub text: String,
}

impl Wait {
    /// `{owner, code, text}`.
    #[must_use]
    pub fn json(&self) -> Value {
        json!({"owner": self.owner, "code": self.code, "text": self.text})
    }
}

/// The registry's sentence of `owner`'s `code`.
#[must_use]
pub fn registry_ko(owner: &str, code: &str) -> Option<&'static str> {
    stock_reasons::Owner::from_id(owner)
        .and_then(|o| stock_reasons::Reason::parse(o, code))
        .map(stock_reasons::Reason::ko)
}

/// A registry sentence's head — before its first ` — ` (the tail names the list or the screen the
/// sentence was written for).
fn head(text: &str) -> &str {
    text.split(" — ").next().unwrap_or(text).trim()
}

/// The wait of a registry code, in its head words; a code the registry does not hold says so.
fn registered(owner: &'static str, code: &str) -> Wait {
    Wait {
        owner,
        code: code.to_owned(),
        text: registry_ko(owner, code).map_or_else(
            || "사유 사전에 이 사유의 말이 없음".to_owned(),
            |ko| head(ko).to_owned(),
        ),
    }
}

/// The runner's record of a setup's candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Runner<'a> {
    /// `DISCOVERED` · `OBSERVING` · `SCENARIO_READY` · `CLOSED`.
    pub state: &'a str,
    /// The entry state, from `SCENARIO_READY` on.
    pub entry: Option<&'a str>,
    /// The terminal reason of a closed candidate.
    pub terminal: Option<&'a str>,
    /// An `ARMED` entry was judged inside today's session (the runner's list rule).
    pub armed_today: bool,
}

/// The AI's verdict of a setup as the 후보 page reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ai<'a> {
    Final,
    Watch,
    Reject,
    /// No verdict: the 후보 page's cause code and words.
    None {
        code: &'a str,
        words: &'a str,
    },
    /// No card row this session, so no review either: the candidate's own C/D grade of the
    /// session (`candidate_day_names`), when it has one.
    NoCard {
        grade: Option<&'a str>,
    },
}

/// What one setup's stage is decided on (module doc).
#[derive(Clone, Copy, Debug)]
pub struct SetupFacts<'a> {
    /// `KR` · `US` — the grades a new entry admits there (`candidates::reviewed_grades`).
    pub market: &'a str,
    /// `S` · `A` · `B` · `C` · `UNGRADED` (a setup with no card row: `None`).
    pub stock_grade: Option<&'a str>,
    pub ai: Ai<'a>,
    /// `None` = no runner record of the candidate.
    pub runner: Option<Runner<'a>>,
    /// The gate preview's `(verdict, codes)`.
    pub gate: Option<(&'a str, Option<&'a str>)>,
}

/// The entry's wait words while it waits for its price.
fn entry_wait(runner: &Runner<'_>) -> Wait {
    match runner.entry {
        Some("ARMED") if runner.armed_today => registered("lists", "LISTS_ARMED_IN_SESSION"),
        Some("ARMED") => registered("lists", "LISTS_SESSION_PASSED"),
        Some("WATCH") => registered("lists", "LISTS_ENTRY_WATCH"),
        _ => registered("lists", "LISTS_NO_ENTRY"),
    }
}

/// The gate preview's refusal (`GATE_<n>;<§15 reason>[;<condition>]`) in the registry's words —
/// the condition's (owner `gate`, then `desk`, `no_trade`), else the §15 reason's (`no_trade`,
/// then `gate`).
#[must_use]
pub fn gate_refusal(codes: Option<&str>) -> Wait {
    let parts: Vec<&str> = codes
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let looked = |code: &str, owners: &[&'static str]| -> Option<(&'static str, &'static str)> {
        owners
            .iter()
            .find_map(|owner| registry_ko(owner, code).map(|ko| (*owner, ko)))
    };
    let found = parts
        .get(2)
        .and_then(|c| looked(c, &["gate", "desk", "no_trade"]).map(|hit| (*c, hit)))
        .or_else(|| {
            parts
                .get(1)
                .and_then(|c| looked(c, &["no_trade", "gate"]).map(|hit| (*c, hit)))
        });
    match found {
        Some((code, (owner, ko))) => Wait {
            owner,
            code: code.to_owned(),
            text: format!("러너 관문이 막음 — {}", head(ko)),
        },
        None => Wait {
            owner: "gate",
            code: codes.unwrap_or("").to_owned(),
            text: "러너 관문이 막음 — 사유 사전에서 이 관문 사유의 말을 찾지 못함".to_owned(),
        },
    }
}

/// The stage of one setup and what it waits on (module doc, "Stage").
#[must_use]
pub fn setup_stage(f: &SetupFacts<'_>) -> (Stage, Wait) {
    let Some(runner) = f.runner else {
        return (Stage::Observe, registered("lists", "LISTS_CANDIDATE_GONE"));
    };
    if runner.state == "CLOSED" {
        let code = runner.terminal.map_or_else(
            || "LISTS_CANDIDATE_CLOSED".to_owned(),
            |t| format!("LISTS_CANDIDATE_CLOSED{{terminal={t}}}"),
        );
        let text = super::lists::lists_reason(&code).map_or_else(|why| why, |(_, words)| words);
        return (
            Stage::Observe,
            Wait {
                owner: "lists",
                code,
                text,
            },
        );
    }
    match runner.entry {
        Some("ACTIVE") => return (Stage::Held, registered("lists", "LISTS_LOT_OPENED")),
        Some("ORDER_PENDING") => {
            return (
                Stage::Order,
                registered("lists", "LISTS_ENTRY_ORDER_PENDING"),
            );
        }
        Some("TRIGGERED") => {
            if let Some(("REFUSED", codes)) = f.gate {
                return (Stage::GateRefused, gate_refusal(codes));
            }
            return (Stage::Signal, registered("lists", "LISTS_ENTRY_TRIGGERED"));
        }
        _ => {}
    }
    if runner.state != "SCENARIO_READY" {
        return (
            Stage::Observe,
            registered("lists", "LISTS_NOT_SCENARIO_READY"),
        );
    }
    if let Ai::NoCard { grade } = f.ai {
        let wait = match grade {
            Some(grade) => {
                let mut w = registered("desk", "DESK_GRADE_NOT_ADMITTED");
                w.text = format!("{} (카드 {grade})", w.text);
                w
            }
            None => registered("lists", "LISTS_PREVIEW_NOT_COMPUTED"),
        };
        return (Stage::Observe, wait);
    }
    let grade = f.stock_grade.unwrap_or("UNGRADED");
    let admitted = crate::report::select::candidates::reviewed_grades(if f.market == "KR" {
        stock_domain::market::MarketId::Kr
    } else {
        stock_domain::market::MarketId::Us
    });
    if !admitted.contains(&grade) {
        let mut w = registered("gate", "GATE_STOCK_GRADE_NOT_ADMITTED");
        let word = if grade == "UNGRADED" {
            "등급 없음"
        } else {
            grade
        };
        w.text = format!("{} (종목 등급 {word})", w.text);
        return (Stage::Observe, w);
    }
    if matches!(f.ai, Ai::Reject | Ai::Watch) {
        let mut w = registered("gate", "GATE_AI_NOT_FINAL");
        let (word, stage) = if f.ai == Ai::Reject {
            ("제외", Stage::AiReject)
        } else {
            ("관심", Stage::AiWatch)
        };
        w.text = format!("{} (AI {word})", w.text);
        return (stage, w);
    }
    if let Some(("REFUSED", codes)) = f.gate {
        return (Stage::GateRefused, gate_refusal(codes));
    }
    if runner.entry == Some("ARMED") {
        // Armed with no AI verdict: the rule trades it — the line says why there is none.
        let mut wait = entry_wait(&runner);
        if let Ai::None { words, .. } = f.ai {
            wait.text = format!("{words}, {}", wait.text);
        }
        return (Stage::EntryWait, wait);
    }
    match f.ai {
        Ai::Final => (Stage::AiSelected, entry_wait(&runner)),
        Ai::None { code, words } => {
            let entry = entry_wait(&runner);
            (
                Stage::Candidate,
                Wait {
                    owner: "ai_selection",
                    code: code.to_owned(),
                    text: format!("{words}, {}", entry.text),
                },
            )
        }
        // Handled above; a reachable arm keeps the compiler honest.
        Ai::Reject | Ai::Watch | Ai::NoCard { .. } => (Stage::Observe, entry_wait(&runner)),
    }
}

/// One of the card's largest contributions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Top {
    /// The measure's id.
    pub item: String,
    /// `P` (the playbook card) · `S` (the story).
    pub card: String,
    /// Its Korean name, when the name tables hold it.
    pub name: Option<&'static str>,
    /// Its fulfilment, ppm.
    pub f_ppm: i64,
    /// `f × weight × the card's share`, ppm³ — the order only.
    pub weight: i128,
}

impl Top {
    /// `{item, card, name, f_ppm}`.
    #[must_use]
    pub fn json(&self) -> Value {
        let mut out =
            json!({"item": self.item, "card": self.card, "name": self.name, "f_ppm": self.f_ppm});
        if self.name.is_none() {
            out["name_blank_reason"] = crate::surface_http::blank::not_applicable(
                "이름 표에 없는 점수 항목 — 항목 id 로만 적음",
            );
        }
        out
    }
}

const PPM: i128 = 1_000_000;

/// The card's one or two largest contributions (module doc, "The reason line"): `indicators` the
/// card's `indicators_json`, `score` its `C`, `p` · `s` · `w` its playbook score, story score and
/// story weight (ppm).
#[must_use]
pub fn top_measures(
    indicators: &Value,
    score: i64,
    p: Option<i64>,
    s: Option<i64>,
    w: Option<i64>,
) -> Vec<Top> {
    // The story is in force when the card's score is its blend (`StoryCard::combine`).
    let in_force = match (p, s, w) {
        (Some(p), Some(s), Some(w)) => {
            let w = i128::from(w.clamp(0, 1_000_000));
            (w * i128::from(s) + (PPM - w) * i128::from(p)) / PPM == i128::from(score)
        }
        _ => false,
    };
    let w = i128::from(w.unwrap_or(0).clamp(0, 1_000_000));
    let mut out: Vec<Top> = indicators
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let item = r["id"].as_str()?;
            let card = r["card"].as_str().unwrap_or("P");
            let f = r["f_ppm"].as_i64()?;
            let weight = r["weight_ppm"].as_i64().unwrap_or(0);
            let share = match (card, in_force) {
                ("S", true) => w,
                ("S", false) => 0,
                (_, true) => PPM - w,
                (_, false) => PPM,
            };
            let contribution = i128::from(f) * i128::from(weight) * share;
            (contribution > 0).then(|| Top {
                item: item.to_owned(),
                card: card.to_owned(),
                name: if card == "S" {
                    facts::story_item_name(item)
                } else {
                    facts::measure_name(item)
                },
                f_ppm: f,
                weight: contribution,
            })
        })
        .collect();
    out.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.item.cmp(&b.item)));
    out.truncate(2);
    out
}

/// A name's short form for the line: before its first `(` and its first ` — `.
#[must_use]
pub fn short(name: &str) -> &str {
    let cut = name.find('(').unwrap_or(name.len());
    head(&name[..cut]).trim()
}

/// `(level − mark) ÷ mark` in bp as the line states it: `+1.20%` · `−0.35%` · `0.00%`.
#[must_use]
pub fn distance_text(bp: i64) -> String {
    let sign = match bp.signum() {
        1 => "+",
        -1 => "\u{2212}",
        _ => "",
    };
    let abs = bp.unsigned_abs();
    format!("{sign}{}.{:02}%", abs / 100, abs % 100)
}

/// The reason line (module doc): `setup` the playbook code (`None` = no card), `top` the card's
/// contributions (`None` = no card to read them from), `wait` the stage's wait, `distance_bp` the
/// entry's distance from the mark (stated while `stage` waits for its price).
#[must_use]
pub fn reason_line(
    setup: Option<&str>,
    top: Option<&[Top]>,
    stage: Stage,
    wait: &Wait,
    distance_bp: Option<i64>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    match setup {
        Some(code) => parts.push(short(facts::setup_name(code)).to_owned()),
        None => parts.push("셋업 카드 없음".to_owned()),
    }
    if let Some(top) = top {
        if top.is_empty() {
            parts.push("점수 카드에서 기여를 읽은 항목 없음".to_owned());
        } else {
            let names: Vec<&str> = top
                .iter()
                .map(|t| t.name.map_or("이름 표에 없는 점수 항목", short))
                .collect();
            parts.push(format!("강점 {}", names.join(", ")));
        }
    }
    let mut wait_words = wait.text.clone();
    if stage.waits_for_price()
        && let Some(bp) = distance_bp
    {
        wait_words = format!("{wait_words}, 진입가까지 {}", distance_text(bp));
    }
    parts.push(wait_words);
    parts.join(" · ")
}

/// The index of the lead among `entries` — `(stage, AI final rank, card score, key)` each (module
/// doc, "The lead setup"); `None` for no entry.
#[must_use]
pub fn lead_of(entries: &[(Stage, Option<i64>, i64, &str)]) -> Option<usize> {
    (0..entries.len()).min_by(|&a, &b| {
        let (sa, ra, ca, ka) = entries[a];
        let (sb, rb, cb, kb) = entries[b];
        sb.rank()
            .cmp(&sa.rank())
            .then_with(|| ra.unwrap_or(i64::MAX).cmp(&rb.unwrap_or(i64::MAX)))
            .then_with(|| cb.cmp(&ca))
            .then_with(|| ka.cmp(kb))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner<'a>(state: &'a str, entry: Option<&'a str>) -> Option<Runner<'a>> {
        Some(Runner {
            state,
            entry,
            terminal: None,
            armed_today: true,
        })
    }

    fn fx<'a>(
        grade: &'a str,
        ai: Ai<'a>,
        runner: Option<Runner<'a>>,
        gate: Option<(&'a str, Option<&'a str>)>,
    ) -> SetupFacts<'a> {
        SetupFacts {
            market: "US",
            stock_grade: Some(grade),
            ai,
            runner,
            gate,
        }
    }

    const PENDING: Ai<'static> = Ai::None {
        code: "AI_RUNNING",
        words: "AI 검수 중",
    };

    #[test]
    fn every_stage_is_reached_from_the_runners_facts() {
        let ready = |entry: &'static str| runner("SCENARIO_READY", Some(entry));
        let cases: [(SetupFacts<'_>, Stage); 14] = [
            (fx("S", Ai::Final, None, None), Stage::Observe),
            (
                fx("S", Ai::Final, runner("OBSERVING", None), None),
                Stage::Observe,
            ),
            (fx("B", Ai::Final, ready("WATCH"), None), Stage::Observe),
            (
                fx("S", Ai::NoCard { grade: Some("C") }, ready("WATCH"), None),
                Stage::Observe,
            ),
            (fx("A", PENDING, ready("WATCH"), None), Stage::Candidate),
            (fx("S", Ai::Final, ready("WATCH"), None), Stage::AiSelected),
            (fx("S", Ai::Final, ready("ARMED"), None), Stage::EntryWait),
            (fx("S", Ai::Final, ready("TRIGGERED"), None), Stage::Signal),
            // A signal the gate refused cannot trade: the refusal is shown, not the signal.
            (
                fx(
                    "A",
                    Ai::Watch,
                    ready("TRIGGERED"),
                    Some(("REFUSED", Some("GATE_19;SAFETY_DENY;GATE_AI_NOT_FINAL"))),
                ),
                Stage::GateRefused,
            ),
            (
                fx("S", Ai::Final, ready("ORDER_PENDING"), None),
                Stage::Order,
            ),
            // A held lot is held whatever its grade or verdict says now.
            (fx("B", Ai::Reject, ready("ACTIVE"), None), Stage::Held),
            (fx("A", Ai::Watch, ready("ARMED"), None), Stage::AiWatch),
            (fx("S", Ai::Reject, ready("WATCH"), None), Stage::AiReject),
            (
                fx(
                    "S",
                    Ai::Final,
                    ready("ARMED"),
                    Some(("REFUSED", Some("GATE_4;CAPITAL_DENY"))),
                ),
                Stage::GateRefused,
            ),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (f, want) in &cases {
            let (stage, wait) = setup_stage(f);
            assert_eq!(stage, *want, "{f:?}");
            assert!(
                !wait.text.is_empty() && !wait.text.contains("사유 사전에"),
                "{wait:?}"
            );
            seen.insert(stage.code());
        }
        assert_eq!(seen.len(), STAGES.len(), "{seen:?}");
    }

    #[test]
    fn a_preview_that_did_not_judge_is_no_refusal_and_the_ai_gate_is_the_ais() {
        let ready = runner("SCENARIO_READY", Some("WATCH"));
        let (stage, _) = setup_stage(&fx(
            "S",
            Ai::Final,
            ready,
            Some(("NOT_PREVIEWED", Some("NOT_PREVIEWED;QUEUED"))),
        ));
        assert_eq!(stage, Stage::AiSelected);
        let (stage, wait) = setup_stage(&fx(
            "A",
            Ai::Watch,
            ready,
            Some(("REFUSED", Some("GATE_19;SAFETY_DENY;GATE_AI_NOT_FINAL"))),
        ));
        assert_eq!(stage, Stage::AiWatch);
        assert!(wait.text.starts_with("AI 최종 후보 아님"), "{wait:?}");
        // A refusal's condition in the registry's words, never its code.
        let refused = gate_refusal(Some("GATE_4;CAPITAL_DENY"));
        assert!(
            refused.text.starts_with("러너 관문이 막음 — "),
            "{refused:?}"
        );
        assert!(!refused.text.contains("CAPITAL_DENY"));
    }

    #[test]
    fn a_closed_candidate_states_its_terminal_reason() {
        let closed = Some(Runner {
            state: "CLOSED",
            entry: Some("WATCH"),
            terminal: Some("THESIS_INVALIDATED"),
            armed_today: false,
        });
        let (stage, wait) = setup_stage(&fx("S", Ai::Final, closed, None));
        assert_eq!(stage, Stage::Observe);
        assert_eq!(
            wait.code,
            "LISTS_CANDIDATE_CLOSED{terminal=THESIS_INVALIDATED}"
        );
        assert!(!wait.text.contains("THESIS_INVALIDATED"), "{wait:?}");
    }

    #[test]
    fn the_top_contributions_weigh_each_card_by_its_share() {
        // C = 0.5·S + 0.5·P (w 0.5, S 0.9, P 0.6 → C 0.75): the story counts.
        let indicators = json!([
            {"card": "P", "id": "rvol_tod", "f_ppm": 800_000, "weight_ppm": 300_000, "status": "KNOWN"},
            {"card": "P", "id": "trend_sma50_slope_pct", "f_ppm": null, "weight_ppm": 200_000, "status": "UNKNOWN"},
            {"card": "P", "id": "zone_hold_at_e", "f_ppm": 100_000, "weight_ppm": 500_000, "status": "KNOWN"},
            {"card": "S", "id": "earn_growth", "f_ppm": 900_000, "weight_ppm": 500_000, "status": "KNOWN"}
        ]);
        let top = top_measures(
            &indicators,
            750_000,
            Some(600_000),
            Some(900_000),
            Some(500_000),
        );
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].item, "earn_growth");
        assert_eq!(top[1].item, "rvol_tod");
        assert!(top.iter().all(|t| t.name.is_some()));
        // The story not in force (C = P): its items count for nothing.
        let top = top_measures(
            &indicators,
            600_000,
            Some(600_000),
            Some(900_000),
            Some(500_000),
        );
        assert_eq!(top[0].item, "rvol_tod");
        assert!(top.iter().all(|t| t.card == "P"));
        // Nothing known: no contribution — the line says so.
        let none = top_measures(&json!([]), 600_000, None, None, None);
        assert!(none.is_empty());
        let wait = registered("lists", "LISTS_ENTRY_WATCH");
        let line = reason_line(
            Some("PB_PULL"),
            Some(&none),
            Stage::AiSelected,
            &wait,
            Some(-120),
        );
        assert_eq!(
            line,
            "눌림 매수 · 점수 카드에서 기여를 읽은 항목 없음 · 시나리오가 준비되고 진입 대기는 아직 안 걸림, 진입가까지 \u{2212}1.20%"
        );
    }

    #[test]
    fn the_reason_line_names_the_setup_the_strengths_and_the_wait() {
        let indicators = json!([
            {"card": "P", "id": "rvol_tod", "f_ppm": 800_000, "weight_ppm": 300_000, "status": "KNOWN"},
            {"card": "S", "id": "earn_growth", "f_ppm": 900_000, "weight_ppm": 500_000, "status": "KNOWN"}
        ]);
        let top = top_measures(
            &indicators,
            750_000,
            Some(600_000),
            Some(900_000),
            Some(500_000),
        );
        let (stage, wait) = setup_stage(&fx(
            "S",
            Ai::Final,
            runner("SCENARIO_READY", Some("ARMED")),
            None,
        ));
        let line = reason_line(Some("PB_PULL"), Some(&top), stage, &wait, Some(35));
        assert_eq!(
            line,
            "눌림 매수 · 강점 실적 성장, 시간대 거래량 배수 · 오늘 세션에 진입 대기 걸림, 진입가까지 +0.35%"
        );
        // No card: the setup part says so, no strengths part; a held lot states no distance.
        let (stage, wait) = setup_stage(&fx(
            "S",
            Ai::NoCard { grade: None },
            runner("SCENARIO_READY", Some("ACTIVE")),
            None,
        ));
        assert_eq!(stage, Stage::Held);
        let line = reason_line(None, None, stage, &wait, Some(35));
        assert_eq!(line, "셋업 카드 없음 · 진입이 체결돼 포지션이 열림");
    }

    #[test]
    fn the_lead_is_the_furthest_setup_then_the_ai_rank_then_the_score() {
        let entries = [
            (Stage::AiWatch, None, 900_000, "a|PB_BRK"),
            (Stage::AiSelected, Some(2), 600_000, "a|PB_PULL"),
            (Stage::AiSelected, Some(1), 500_000, "a|PB_RET"),
        ];
        assert_eq!(lead_of(&entries), Some(2));
        let entries = [
            (Stage::Observe, None, 0, "a|"),
            (Stage::Observe, None, 700_000, "a|PB_PULL"),
        ];
        assert_eq!(lead_of(&entries), Some(1));
        assert_eq!(lead_of(&[]), None);
    }

    #[test]
    fn every_story_item_has_a_korean_name() {
        let unnamed: Vec<&str> = stock_strategy::playbook::story::ITEMS
            .into_iter()
            .filter(|id| facts::story_item_name(id).is_none())
            .collect();
        assert!(unnamed.is_empty(), "{unnamed:?}");
        assert_eq!(
            short("시간대 거래량 배수(같은 시각 평균 대비)"),
            "시간대 거래량 배수"
        );
        assert_eq!(
            short("뉴스 어조 — 최근 3일 호재·악재가 평소보다 많은 정도"),
            "뉴스 어조"
        );
        assert_eq!(distance_text(0), "0.00%");
        assert_eq!(distance_text(-5), "\u{2212}0.05%");
    }
}
