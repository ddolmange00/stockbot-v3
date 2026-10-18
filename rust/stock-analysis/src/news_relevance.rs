//! Whether a Naver news search result is about the company searched — the retired Python's
//! relevance rule (`stockbot/strategies/signals/event/news_velocity.explain_relevance`, applied by
//! `naver_news.fetch_naver_news` before any count; G2-T4 2026-10-19 MED-HIGH: the KR company news
//! counted every raw item of a name search). One rule for every Rust reader of KR search results:
//! the screen's and the company analysis's news ([`crate::screen_sources::news_entry`]) and the
//! desk's market news (`stock-host desk_collect::kr_market_news`, without a dictionary).
//!
//! # The rule ([`explain_clean`], over the cleaned title and description — [`clean_text`])
//!
//! * No name → kept (`FAIL_OPEN`: a missing name must not drop the whole news signal).
//! * The name **mentioned** in the title → kept. A mention ([`mention_indices`]) is the name not
//!   continuing a token on its left (`신한화학` holds no `한화`) and, on its right, either nothing
//!   of a token, or — **dictionary mode** (`longer`: the other listed names that start with the
//!   name, [`ListedNames::longer_than`]) — anything but the start of such a name (`카카오톡` is
//!   카카오, `카카오페이` is not), or — **fallback mode** (no dictionary) — one of the noun
//!   particles ([`PARTICLE_SUFFIXES`]: `카카오는` is 카카오, `카카오페이` is not).
//! * Else mentioned in the description → dropped when every mention sits in a list
//!   ([`is_enumeration_mention`]: a separator `·` `,` `、` before or after, or ` 등` after —
//!   `삼성전자·카카오 등 대형주 일제 급락`), kept when the title or the description holds a
//!   financial word ([`FINANCIAL_CONTEXT_KEYWORDS`], the first in sorted order is reported),
//!   dropped otherwise.
//! * Not mentioned → dropped.
//!
//! The dictionary is the KR listed names the analysis lake's `instrument_reference` states by the
//! cutoff ([`ListedNames::from_references`] — the KIS masters and the KRX daily, no network); the
//! Python added DART's corporation names (unlisted subsidiaries such as 카카오모빌리티), which the
//! lake does not hold: such a name reads as the parent's mention (the Python's own fallback before
//! the DART merge). An empty dictionary is fallback mode.

use std::collections::HashMap;

use crate::business_us::unescape;
use crate::company_news::NewsRow;
use crate::py_compat::py_strip;
use crate::staging::ReferenceRow;

/// The rule's version (the counts it filters are [`crate::news_tone::RULE`]'s).
pub const RULE: &str = "news-relevance.2026-10-19.1";

/// `news_velocity._PARTICLE_SUFFIXES`: the noun particles a name may carry and still be the name
/// (fallback mode).
pub const PARTICLE_SUFFIXES: [&str; 25] = [
    "는", "은", "이", "가", "을", "를", "의", "와", "과", "도", "만", "로", "에", "랑", "에서",
    "에게", "으로", "부터", "까지", "마저", "조차", "라며", "라는", "이라", "처럼",
];
/// `news_velocity._ENUM_SEPARATORS`.
pub const ENUM_SEPARATORS: [char; 3] = ['·', ',', '、'];
/// `news_velocity._FINANCIAL_CONTEXT_KEYWORDS`, sorted (the reported keyword is the first found).
pub const FINANCIAL_CONTEXT_KEYWORDS: [&str; 22] = [
    "거래량",
    "공급계약",
    "공시",
    "급등",
    "급락",
    "매출",
    "목표가",
    "무상증자",
    "배당",
    "상한가",
    "수주",
    "순이익",
    "신고가",
    "실적",
    "영업이익",
    "유상증자",
    "자사주",
    "주가",
    "지분",
    "투자의견",
    "하한가",
    "합병",
];

/// How [`explain_clean`] decided (`news_velocity.RELEVANCE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    /// No name to judge by: kept.
    FailOpen,
    /// Mentioned in the title: kept.
    Title,
    /// Mentioned in the description, with this financial word: kept.
    DescFinancial(&'static str),
    /// Mentioned in the description only in a list: dropped.
    DropEnumeration,
    /// Mentioned in the description without a financial word: dropped.
    DropDesc,
    /// Not mentioned: dropped.
    DropNoMention,
}

impl Branch {
    /// Whether the result is kept.
    pub fn kept(self) -> bool {
        matches!(
            self,
            Branch::FailOpen | Branch::Title | Branch::DescFinancial(_)
        )
    }
}

/// `news_velocity._clean_text`: the `<b>` / `</b>` highlights removed, then the character
/// references decoded (`html.unescape`).
pub fn clean_text(raw: &str) -> String {
    unescape(&raw.replace("<b>", "").replace("</b>", ""))
}

/// `news_velocity._is_token_char`: a Hangul syllable or `str.isalnum()`.
fn is_token_char(ch: char) -> bool {
    ('가'..='힣').contains(&ch) || ch.is_alphanumeric()
}

fn starts_with_at(text: &[char], at: usize, name: &[char]) -> bool {
    text.len() >= at + name.len() && text[at..at + name.len()] == *name
}

/// `news_velocity._mention_indices(text, name, longer_names=longer)` (module doc): where `name`
/// stands as a mention in `text`.
pub fn mention_indices(text: &[char], name: &[char], longer: &[Vec<char>]) -> Vec<usize> {
    let mut out = Vec::new();
    if name.is_empty() || name.len() > text.len() {
        return out;
    }
    for at in 0..=text.len() - name.len() {
        if !starts_with_at(text, at, name) {
            continue;
        }
        if at > 0 && is_token_char(text[at - 1]) {
            continue;
        }
        let end = at + name.len();
        let mut stop = end;
        while stop < text.len() && is_token_char(text[stop]) {
            stop += 1;
        }
        if stop > end {
            if longer.is_empty() {
                let suffix: String = text[end..stop].iter().collect();
                if !PARTICLE_SUFFIXES.contains(&suffix.as_str()) {
                    continue;
                }
            } else if longer.iter().any(|l| starts_with_at(text, at, l)) {
                continue;
            }
        }
        out.push(at);
    }
    out
}

/// `news_velocity._is_enumeration_mention`: every mention of `name` in `text` sits in a list.
pub fn is_enumeration_mention(text: &[char], name: &[char], longer: &[Vec<char>]) -> bool {
    let indices = mention_indices(text, name, longer);
    if indices.is_empty() {
        return false;
    }
    indices.iter().all(|at| {
        let before = at.checked_sub(1).map(|i| text[i]);
        let after = &text[at + name.len()..];
        let enum_before = before.is_some_and(|ch| ENUM_SEPARATORS.contains(&ch));
        let enum_after = after.first().is_some_and(|ch| ENUM_SEPARATORS.contains(ch))
            || after.starts_with(&[' ', '등']);
        enum_before || enum_after
    })
}

/// `news_velocity.explain_relevance` over the already cleaned `title` and `description`
/// ([`clean_text`]; a caller with its own `html.unescape` cleans with it): the branch.
pub fn explain_clean(name: &str, title: &str, description: &str, longer: &[Vec<char>]) -> Branch {
    let name = py_strip(name);
    if name.is_empty() {
        return Branch::FailOpen;
    }
    let name: Vec<char> = name.chars().collect();
    let title_chars: Vec<char> = title.chars().collect();
    if !mention_indices(&title_chars, &name, longer).is_empty() {
        return Branch::Title;
    }
    let desc_chars: Vec<char> = description.chars().collect();
    if mention_indices(&desc_chars, &name, longer).is_empty() {
        return Branch::DropNoMention;
    }
    if is_enumeration_mention(&desc_chars, &name, longer) {
        return Branch::DropEnumeration;
    }
    FINANCIAL_CONTEXT_KEYWORDS
        .iter()
        .copied()
        .find(|k| title.contains(k) || description.contains(k))
        .map_or(Branch::DropDesc, Branch::DescFinancial)
}

/// [`explain_clean`] of the raw `title` and `description` as Naver sent them.
pub fn explain(name: &str, title: &str, description: &str, longer: &[Vec<char>]) -> Branch {
    explain_clean(name, &clean_text(title), &clean_text(description), longer)
}

/// Whether the result is kept ([`explain`]).
pub fn is_relevant(name: &str, title: &str, description: &str, longer: &[Vec<char>]) -> bool {
    explain(name, title, description, longer).kept()
}

/// The KR listed names of the dictionary mode (module doc), sorted, each once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListedNames {
    names: Vec<String>,
}

impl ListedNames {
    /// The dictionary of `names` (blank ones left out).
    pub fn from_names<I: IntoIterator<Item = String>>(names: I) -> ListedNames {
        let mut names: Vec<String> = names
            .into_iter()
            .map(|n| py_strip(&n).to_string())
            .filter(|n| !n.is_empty())
            .collect();
        names.sort();
        names.dedup();
        ListedNames { names }
    }

    /// The names the KR `instrument_reference` rows state (`name`, the first text column),
    /// received by `cutoff_ns` (a row without a receipt instant counts from its ingest).
    pub fn from_references<'a, I: IntoIterator<Item = &'a ReferenceRow>>(
        rows: I,
        cutoff_ns: i64,
    ) -> ListedNames {
        ListedNames::from_names(
            rows.into_iter()
                .filter(|r| r.market == "KR")
                .filter(|r| r.available_at_ns.unwrap_or(r.ingested_at_ns) <= cutoff_ns)
                .filter_map(|r| r.texts.first().cloned().flatten()),
        )
    }

    /// Whether no name is known (fallback mode).
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The other listed names that start with `name` (`news_naver.NaverNewsProvider`'s `longer`):
    /// the names sort after it, contiguously.
    pub fn longer_than(&self, name: &str) -> Vec<Vec<char>> {
        let name = py_strip(name);
        if name.is_empty() {
            return Vec::new();
        }
        let from = self.names.partition_point(|n| n.as_str() < name);
        self.names[from..]
            .iter()
            .take_while(|n| n.starts_with(name))
            .filter(|n| n.as_str() != name)
            .map(|n| n.chars().collect())
            .collect()
    }
}

/// The rule over KR search results ([`crate::company_news`] rows): the dictionary and each
/// searched name's longer names, found once.
#[derive(Clone, Debug)]
pub struct Relevance<'a> {
    names: &'a ListedNames,
    longer: HashMap<String, Vec<Vec<char>>>,
}

impl<'a> Relevance<'a> {
    /// The rule with `names` (empty = fallback mode).
    pub fn new(names: &'a ListedNames) -> Relevance<'a> {
        Relevance {
            names,
            longer: HashMap::new(),
        }
    }

    /// Whether the item `row` is about the company its search asked (`name_queried`; its title
    /// and description as Naver sent them, [`is_relevant`]).
    pub fn kept(&mut self, row: &NewsRow) -> bool {
        let name = row.name_queried.as_deref().unwrap_or_default();
        let names = self.names;
        let longer = self
            .longer
            .entry(name.to_string())
            .or_insert_with(|| names.longer_than(name));
        is_relevant(
            name,
            row.headline.as_deref().unwrap_or_default(),
            row.summary.as_deref().unwrap_or_default(),
            longer,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no() -> Vec<Vec<char>> {
        Vec::new()
    }

    fn names(list: &[&str]) -> Vec<Vec<char>> {
        list.iter().map(|n| n.chars().collect()).collect()
    }

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// `test_news_velocity.py` TestRelevanceFilter: the measured false positives dropped, the
    /// title mentions kept (entertainment names too, Naver's `<b>` highlights read through).
    #[test]
    fn the_measured_false_positives_are_dropped() {
        assert!(!is_relevant(
            "카카오",
            "스페인 쿠쿠레야의 파격 우승 공약",
            "카카오톡으로 기사를 공유하세요",
            &no()
        ));
        assert!(!is_relevant(
            "파라다이스",
            "영화 '007 카지노 로얄' 다니엘 크레이그",
            "제임스 본드 시리즈",
            &no()
        ));
        assert!(is_relevant(
            "에넥스",
            "이번주 급등주는 에넥스…185% 상승률 1위",
            "",
            &no()
        ));
        assert!(is_relevant(
            "하이브",
            "하이브, 월드투어 콘서트 전석 매진",
            "",
            &no()
        ));
        assert!(is_relevant(
            "현대해상",
            "강연하는 정경선 <b>현대해상</b> 부사장",
            "",
            &no()
        ));
        assert!(is_relevant(
            "카카오",
            "IT 업계 동향",
            "카카오 주가 급등에 투자자 관심",
            &no()
        ));
        assert!(!is_relevant(
            "카카오",
            "IT 업계 동향",
            "카카오 서비스 화면 캡처",
            &no()
        ));
        assert!(is_relevant("", "아무 기사", "", &no()));
        assert!(is_relevant(" ", "아무 기사", "", &no()));
        assert!(!is_relevant(
            "삼성전자",
            "스페인 축구 소식",
            "삼성전자 TV 로 시청",
            &no()
        ));
        assert!(is_relevant(
            "삼성전자",
            "<b>삼성전자</b> 실적 서프라이즈",
            "",
            &no()
        ));
    }

    /// TestDescKeywordTuning: the listicle words no longer pass, the strong signals do; the branch
    /// and the keyword reported.
    #[test]
    fn the_description_needs_a_financial_word() {
        for (name, title, desc) in [
            (
                "카카오",
                "10만 인공위성 시대…스타트업에 250억",
                "카카오 등 증권가 관심",
            ),
            (
                "카카오",
                "돌아온 외국인…코스피 7200 회복",
                "카카오 등 대형주 매수세 확산",
            ),
            (
                "카카오",
                "'월가의 야만인'은 왜 길을 잃었나",
                "카카오 인수 소문도 있었다",
            ),
            ("두산", "이번주 상장 종목 정리", "두산 계열 상장사 포함"),
            ("하이브", "연예계 소식", "하이브 전속계약 논란"),
        ] {
            assert!(!is_relevant(name, title, desc, &no()), "{name} {desc}");
        }
        for (name, title, desc) in [
            ("대한광통신", "통신장비 업종 들썩", "대한광통신 주가 급등"),
            ("한화", "방산 수출 확대", "한화 3조원 공급계약 체결"),
            ("삼성전자", "반도체 업황", "삼성전자 실적 서프라이즈 전망"),
        ] {
            assert!(is_relevant(name, title, desc, &no()), "{name} {desc}");
        }
        assert_eq!(explain("에넥스", "에넥스 급등", "", &no()), Branch::Title);
        assert_eq!(
            explain("한화", "방산 소식", "한화 공급계약 체결", &no()),
            Branch::DescFinancial("공급계약")
        );
        assert_eq!(
            explain("카카오", "IT 동향", "카카오 화면 캡처", &no()),
            Branch::DropDesc
        );
    }

    /// TestEnumerationFilter: a description that only lists the name drops, a subject mention
    /// survives, a title mention is not judged; ` 등` only when separated.
    #[test]
    fn a_list_of_names_is_not_a_mention() {
        assert_eq!(
            explain(
                "카카오",
                "코스피 급락 마감",
                "삼성전자·카카오 등 대형주 일제 급락",
                &no()
            ),
            Branch::DropEnumeration
        );
        assert!(!is_relevant(
            "카카오",
            "특징주 정리",
            "네이버, 카카오, 크래프톤 주가 흐름",
            &no()
        ));
        assert!(is_relevant(
            "카카오",
            "특징주 정리",
            "카카오는 신사업 발표에 주가 급등",
            &no()
        ));
        assert!(is_relevant(
            "카카오",
            "IT 대형주 동향",
            "네이버·카카오 동반 상승. 카카오의 실적 개선 기대",
            &no()
        ));
        assert!(is_relevant(
            "대한광통신",
            "대한광통신·빛과전자 주가 급등",
            "",
            &no()
        ));
        assert!(is_enumeration_mention(
            &chars("카카오 등 대형주"),
            &chars("카카오"),
            &no()
        ));
        assert!(!is_enumeration_mention(
            &chars("카카오는 오늘"),
            &chars("카카오"),
            &no()
        ));
        assert!(is_enumeration_mention(
            &chars("삼성·카카오"),
            &chars("카카오"),
            &no()
        ));
    }

    /// TestAffiliatePartialMatch (fallback mode): an affiliate's longer name is no mention, a
    /// particle keeps the name, a left extension is another word.
    #[test]
    fn an_affiliate_is_not_the_parent_without_a_dictionary() {
        assert!(!is_relevant(
            "카카오",
            "카카오페이, 결제액 사상 최대",
            "",
            &no()
        ));
        assert!(!is_relevant(
            "카카오",
            "IT 소식",
            "카카오뱅크 주가 급등",
            &no()
        ));
        assert!(!is_relevant(
            "한화",
            "방산 소식",
            "한화에어로스페이스 수주 잭팟",
            &no()
        ));
        assert!(!is_relevant(
            "SK",
            "반도체",
            "SK하이닉스 실적 서프라이즈",
            &no()
        ));
        assert!(is_relevant("카카오", "카카오는 신사업 발표", "", &no()));
        assert!(is_relevant(
            "한화",
            "그룹 소식",
            "한화에서 밝힌 실적 전망",
            &no()
        ));
        assert!(is_relevant(
            "카카오",
            "플랫폼 동향",
            "카카오의 주가 반등",
            &no()
        ));
        assert!(is_relevant("카카오", "카카오 급등", "", &no()));
        let text = chars("카카오페이 급등에도 카카오는 약세");
        assert_eq!(mention_indices(&text, &chars("카카오"), &no()), vec![11]);
        assert!(mention_indices(&chars("신한화학 소식"), &chars("한화"), &no()).is_empty());
    }

    /// TestListedNameDictionary · TestUnlistedSubsidiaries: with the listed names a service name
    /// and a rare particle are the company, a listed affiliate is not; a name the dictionary holds
    /// is no mention, the parent's own token beside it is.
    #[test]
    fn the_dictionary_tells_a_listed_affiliate_from_a_service_name() {
        let longer = names(&["카카오페이", "카카오뱅크", "카카오게임즈"]);
        assert!(is_relevant("카카오", "카카오톡 먹통 사태", "", &longer));
        assert!(is_relevant("카카오", "카카오마저 하락 전환", "", &longer));
        assert!(!is_relevant(
            "카카오",
            "카카오페이 결제액 최대",
            "",
            &longer
        ));
        assert!(!is_relevant(
            "카카오",
            "금융 소식",
            "카카오뱅크 주가 급등",
            &longer
        ));
        let dart = names(&["카카오페이", "카카오모빌리티", "카카오엔터테인먼트"]);
        assert!(!is_relevant(
            "카카오",
            "카카오모빌리티 파업 예고",
            "",
            &dart
        ));
        assert!(is_relevant(
            "카카오",
            "카카오, 자회사 모빌리티 매각 추진",
            "",
            &dart
        ));
        assert!(is_relevant("카카오", "카카오톡 업데이트", "", &dart));
    }

    /// The dictionary from names: sorted, once each; the longer names of a name are the others
    /// that start with it (not itself, not a name it merely contains).
    #[test]
    fn the_listed_names_give_the_longer_names() {
        let listed = ListedNames::from_names(
            [
                "카카오",
                "카카오페이",
                " 카카오뱅크 ",
                "카카오",
                "삼성카카오",
                "카카",
                "",
            ]
            .map(str::to_string),
        );
        assert_eq!(
            listed.longer_than("카카오"),
            names(&["카카오뱅크", "카카오페이"])
        );
        assert!(listed.longer_than("카카오페이").is_empty());
        assert!(listed.longer_than("").is_empty());
        assert!(ListedNames::default().is_empty());
    }
}
