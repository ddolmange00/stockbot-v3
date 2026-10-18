//! Build step of `stock-reasons` — reads `registry/*.toml`, checks every rule of the
//! registry design (`docs/research/2026-10-14-reason-code-registry.md` §4) that the data
//! alone can decide, and writes `$OUT_DIR/generated.rs`. A violation fails the build and
//! names the file and the code: no reason code reaches a binary without its Korean, kind,
//! severity and owner.
//!
//! Files: `registry/_families.toml` (family list), `registry/_inputs.toml` (input names —
//! the source-name dictionary G8 too), `registry/_out_of_scope.toml` (strings the inventory
//! holds that are not reasons — states, tags, modes — each with why; design §6),
//! `registry/_fields.toml` (read-model fields that carry an owner-less code string → the owner
//! that resolves it; design §2-9), and one `registry/<owner id>.toml` per owning machine or
//! stage (`[owner]` + `[[reason]]` rows, row order = registry order). Every other `_*.toml`
//! is refused.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const KINDS: [&str; 7] = [
    "decision", "wait", "refuse", "unjudged", "data_gap", "fault", "record",
];
const SEVERITIES: [&str; 4] = ["info", "notice", "warn", "critical"];
const MEASURES: [&str; 6] = [
    "no_trade",
    "entry_funnel",
    "exit_attribution",
    "pm_events",
    "data_health",
    "ops_alert",
];
const INPUT_STATES: [&str; 7] = [
    "MISSING",
    "NOT_PRODUCED",
    "UNREADABLE",
    "STALE",
    "PARTIAL",
    "CONFLICT",
    "UNSUPPORTED",
];
const ARG_TYPES: [&str; 10] = [
    "u64", "i64", "dec", "date", "ts", "text", "input", "reason", "atom", "row",
];
const MARKETS: [&str; 2] = ["KR", "US"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerFile {
    owner: OwnerHead,
    #[serde(default)]
    reason: Vec<ReasonRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerHead {
    id: String,
    ko: String,
    /// Name of the closed enum generated for this owner (a list whose `match` must be total).
    #[serde(default)]
    closed: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonRow {
    code: String,
    ko: String,
    #[serde(default)]
    detail: Option<String>,
    kind: String,
    severity: String,
    #[serde(default)]
    measure: Vec<String>,
    #[serde(default)]
    evidence: Vec<String>,
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    input_state: Option<String>,
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    args: Args,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    same_as: Option<String>,
    #[serde(default)]
    distinct: Option<String>,
    #[serde(default)]
    markets: Vec<String>,
    #[serde(default)]
    market_note: Option<String>,
    #[serde(default)]
    retired: Option<Retired>,
    #[serde(default)]
    legacy: bool,
    #[serde(default)]
    name_exempt: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retired {
    since: String,
    #[serde(default)]
    by: Option<String>,
    why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Families {
    family: Vec<Family>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Family {
    id: String,
    ko: String,
    #[serde(default)]
    detail: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inputs {
    input: Vec<Input>,
    /// Source ids (read models' `source` values) and their screen names (G8).
    #[serde(default)]
    source: Vec<SourceDecl>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceDecl {
    id: String,
    ko: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    id: String,
    ko: String,
    #[serde(default)]
    source: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct OutOfScope {
    #[serde(default)]
    item: Vec<OutItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutItem {
    code: String,
    why: String,
    /// Where it lives (stage or crate), for the reader.
    #[serde(default)]
    site: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Fields {
    #[serde(default)]
    field: Vec<FieldRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldRow {
    path: String,
    owner: String,
}

const SPECIAL: [&str; 4] = [
    "_families.toml",
    "_inputs.toml",
    "_out_of_scope.toml",
    "_fields.toml",
];

fn main() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("registry");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("registry 폴더를 읽지 못함 {}: {e}", dir.display()))
        .map(|e| e.expect("registry 항목").path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    for p in &paths {
        println!("cargo:rerun-if-changed={}", p.display());
    }

    let read = |p: &Path| {
        std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{} 읽기 실패: {e}", p.display()))
    };
    let families: Families = toml::from_str(&read(&dir.join("_families.toml")))
        .unwrap_or_else(|e| panic!("_families.toml: {e}"));
    let inputs: Inputs = toml::from_str(&read(&dir.join("_inputs.toml")))
        .unwrap_or_else(|e| panic!("_inputs.toml: {e}"));
    let optional =
        |name: &str| -> Option<String> { dir.join(name).exists().then(|| read(&dir.join(name))) };
    let out_of_scope: OutOfScope = optional("_out_of_scope.toml")
        .map_or_else(OutOfScope::default, |t| {
            toml::from_str(&t).unwrap_or_else(|e| panic!("_out_of_scope.toml: {e}"))
        });
    let fields: Fields = optional("_fields.toml").map_or_else(Fields::default, |t| {
        toml::from_str(&t).unwrap_or_else(|e| panic!("_fields.toml: {e}"))
    });
    for p in &paths {
        let name = p.file_name().expect("name").to_string_lossy();
        assert!(
            !name.starts_with('_') || SPECIAL.contains(&name.as_ref()),
            "registry/{name}: 모르는 특수 파일(허용 {SPECIAL:?})"
        );
    }
    let mut out_codes = BTreeSet::new();
    for item in &out_of_scope.item {
        assert!(
            valid_code(&item.code)
                || item.code.chars().all(|c| c.is_ascii_alphanumeric()
                    || c == '_'
                    || c == '.'
                    || c == ':'
                    || c == '-'),
            "_out_of_scope.toml {}: 문자열 형식",
            item.code
        );
        assert!(
            !item.why.trim().is_empty(),
            "_out_of_scope.toml {}: why 가 비어 있음",
            item.code
        );
        assert!(
            item.site
                .as_deref()
                .is_none_or(|site| !site.trim().is_empty()),
            "_out_of_scope.toml {}: site 가 비어 있음",
            item.code
        );
        assert!(
            out_codes.insert(item.code.as_str()),
            "_out_of_scope.toml {}: 중복",
            item.code
        );
    }
    let family_ids: BTreeSet<&str> = families.family.iter().map(|f| f.id.as_str()).collect();
    let input_ids: BTreeSet<&str> = inputs.input.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        family_ids.len(),
        families.family.len(),
        "_families.toml: family id 중복"
    );
    assert_eq!(
        input_ids.len(),
        inputs.input.len(),
        "_inputs.toml: input id 중복"
    );
    for f in &families.family {
        check_ko(&f.ko, "_families.toml", &f.id, &Args::default());
    }
    for i in &inputs.input {
        check_ko(&i.ko, "_inputs.toml", &i.id, &Args::default());
    }
    // Every source an input names has a screen name, and every named source feeds an input.
    let source_ids: BTreeSet<&str> = inputs.source.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        source_ids.len(),
        inputs.source.len(),
        "_inputs.toml: source id 중복"
    );
    for s in &inputs.source {
        check_ko(&s.ko, "_inputs.toml", &s.id, &Args::default());
        assert!(
            inputs.input.iter().any(|i| i.source.contains(&s.id)),
            "_inputs.toml: 원천 {} 을 쓰는 입력이 없음",
            s.id
        );
    }
    for i in &inputs.input {
        for s in &i.source {
            assert!(
                source_ids.contains(s.as_str()),
                "_inputs.toml {}: 원천 {s} 의 이름([[source]])이 없음",
                i.id
            );
        }
    }

    let mut owners: Vec<OwnerFile> = Vec::new();
    for p in paths.iter().filter(|p| {
        !p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('_'))
    }) {
        let name = p.file_stem().expect("stem").to_string_lossy().into_owned();
        let file: OwnerFile =
            toml::from_str(&read(p)).unwrap_or_else(|e| panic!("{name}.toml: {e}"));
        assert_eq!(
            file.owner.id, name,
            "{name}.toml: [owner].id 는 파일 이름과 같아야 함"
        );
        assert!(
            valid_owner(&file.owner.id),
            "{name}.toml: owner id 형식(소문자·숫자·밑줄, 점으로 단계)"
        );
        check_ko(&file.owner.ko, &name, "[owner]", &Args::default());
        owners.push(file);
    }
    assert!(!owners.is_empty(), "registry: 소유 파일이 하나도 없음");
    let mut field_paths = BTreeSet::new();
    for f in &fields.field {
        assert!(
            field_paths.insert(f.path.as_str()),
            "_fields.toml {}: 중복",
            f.path
        );
        assert!(
            owners.iter().any(|o| o.owner.id == f.owner),
            "_fields.toml {}: owner {} 가 레지스트리에 없음",
            f.path,
            f.owner
        );
    }

    // (owner, code) and alias checks, row by row.
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new(); // code -> owners holding it
    let mut all_aliases: BTreeSet<String> = BTreeSet::new();
    for o in &owners {
        let file = &o.owner.id;
        let mut codes = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        let prefix = format!("{}_", file.split('.').next().unwrap_or(file).to_uppercase());
        for r in &o.reason {
            let at = format!("{file}.toml {}", r.code);
            assert!(
                valid_code(&r.code),
                "{at}: 코드 형식(영문자로 시작, 영문자·숫자·밑줄)"
            );
            assert!(
                codes.insert(r.code.as_str()),
                "{at}: 같은 소유 안에서 코드 중복"
            );
            assert!(
                KINDS.contains(&r.kind.as_str()),
                "{at}: kind {} 는 어휘 밖({KINDS:?})",
                r.kind
            );
            assert!(
                SEVERITIES.contains(&r.severity.as_str()),
                "{at}: severity {} 는 어휘 밖",
                r.severity
            );
            for m in &r.measure {
                assert!(
                    MEASURES.contains(&m.as_str()),
                    "{at}: measure {m} 는 어휘 밖({MEASURES:?})"
                );
            }
            for (name, ty) in r.args.iter() {
                assert!(valid_arg_name(name), "{at}: 인자 이름 {name}");
                assert!(
                    valid_arg_type(ty),
                    "{at}: 인자 {name} 의 타입 {ty} 는 어휘 밖({ARG_TYPES:?}, [t], 끝 ?)"
                );
            }
            check_ko(&r.ko, file, &r.code, &r.args);
            if let Some(d) = &r.detail {
                check_text(d, file, &r.code, &r.args);
            }
            if let Some(f) = &r.family {
                assert!(
                    family_ids.contains(f.as_str()),
                    "{at}: family {f} 가 _families.toml 에 없음"
                );
            }
            if r.family.as_deref() == Some("input_state") {
                let st = r
                    .input_state
                    .as_deref()
                    .unwrap_or_else(|| panic!("{at}: input_state family 는 input_state 가 필요"));
                assert!(
                    INPUT_STATES.contains(&st),
                    "{at}: input_state {st} 는 어휘 밖({INPUT_STATES:?})"
                );
                assert!(
                    r.input.is_some() || r.args.contains_key("input"),
                    "{at}: input_state family 는 input(고정) 또는 input 인자가 필요"
                );
            }
            if let Some(i) = &r.input {
                assert!(
                    input_ids.contains(i.as_str()),
                    "{at}: input {i} 가 _inputs.toml 에 없음"
                );
            }
            for m in &r.markets {
                assert!(MARKETS.contains(&m.as_str()), "{at}: market {m}");
            }
            assert!(
                r.markets.is_empty() || r.market_note.is_some(),
                "{at}: 한 시장 전용은 market_note(이유)가 필요"
            );
            if !r.legacy && r.name_exempt.is_none() {
                assert!(
                    r.code.starts_with(&prefix),
                    "{at}: 새 코드는 {prefix} 로 시작(지금 철자면 legacy = true, 예외면 name_exempt = \"이유\")"
                );
            }
            for a in &r.aliases {
                assert!(valid_code(a), "{at}: 별칭 {a} 형식");
                assert!(aliases.insert(a.as_str()), "{at}: 별칭 {a} 중복");
                all_aliases.insert(a.clone());
            }
            if let Some(ret) = &r.retired {
                assert!(
                    !ret.since.is_empty() && !ret.why.is_empty(),
                    "{at}: retired 는 since · why 가 필요"
                );
            }
            all.entry(r.code.clone()).or_default().push(file.clone());
        }
        for a in &aliases {
            assert!(
                !codes.contains(a),
                "{file}.toml: 별칭 {a} 가 같은 소유의 코드와 같음"
            );
        }
    }
    // A string is a reason (a code or an old spelling) or out of scope, never both: the coverage
    // test would place it twice and a reader could take it either way (lead 6e 2026-10-14).
    for code in &out_codes {
        assert!(
            !all.contains_key(*code) && !all_aliases.contains(*code),
            "_out_of_scope.toml {code}: 사유 코드 · 별칭과 겹침 — 둘 중 하나에만 둔다"
        );
    }
    // Cross-owner references: same_as / retired.by must exist; a string held by two owners
    // must say whether it means the same thing.
    let exists = |key: &str| -> bool {
        key.split_once(':').is_some_and(|(owner, code)| {
            owners
                .iter()
                .any(|o| o.owner.id == owner && o.reason.iter().any(|r| r.code == code))
        })
    };
    for o in &owners {
        for r in &o.reason {
            let at = format!("{}.toml {}", o.owner.id, r.code);
            if let Some(s) = &r.same_as {
                assert!(
                    exists(s),
                    "{at}: same_as {s} 가 레지스트리에 없음(owner:CODE)"
                );
            }
            if let Some(by) = r.retired.as_ref().and_then(|x| x.by.as_ref()) {
                assert!(
                    exists(by),
                    "{at}: retired.by {by} 가 레지스트리에 없음(owner:CODE)"
                );
            }
            if all.get(&r.code).is_some_and(|v| v.len() > 1) {
                assert!(
                    r.same_as.is_some() || r.distinct.is_some(),
                    "{at}: 다른 소유에도 같은 문자열 — same_as(같은 뜻) 또는 distinct(다른 뜻, 이유) 중 하나"
                );
            }
        }
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("generated.rs");
    let mut generated = generate(&owners, &families, &inputs);
    let _ = writeln!(
        generated,
        "pub(crate) static OUT_OF_SCOPE: [(&str, &str); {}] = [",
        out_of_scope.item.len()
    );
    for item in &out_of_scope.item {
        let _ = writeln!(generated, "    ({}, {}),", lit(&item.code), lit(&item.why));
    }
    let _ = writeln!(generated, "];\n");
    let _ = writeln!(
        generated,
        "pub(crate) static FIELDS: [(&str, Owner); {}] = [",
        fields.field.len()
    );
    for f in &fields.field {
        let _ = writeln!(
            generated,
            "    ({}, Owner::{}),",
            lit(&f.path),
            camel(&f.owner)
        );
    }
    let _ = writeln!(generated, "];");
    std::fs::write(&out, generated).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

fn valid_owner(id: &str) -> bool {
    !id.is_empty()
        && id.split('.').all(|seg| {
            let mut c = seg.chars();
            c.next().is_some_and(|f| f.is_ascii_lowercase())
                && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
        })
}

fn valid_code(code: &str) -> bool {
    let mut c = code.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic())
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

fn valid_arg_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
}

fn valid_arg_type(ty: &str) -> bool {
    let t = ty.strip_suffix('?').unwrap_or(ty);
    let t = t
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .unwrap_or(t);
    ARG_TYPES.contains(&t)
}

/// A row's arguments in the order the row declares them: `Entry::args` keeps that order and
/// `Display for ReasonRef` writes the text form in it (`CODE{input=…,have=…}`). `toml`'s
/// `preserve_order` keeps the document order up to here; a map would sort the names.
#[derive(Default)]
struct Args(Vec<(String, String)>);

impl Args {
    fn iter(&self) -> std::slice::Iter<'_, (String, String)> {
        self.0.iter()
    }

    fn contains_key(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n == name)
    }
}

impl<'de> Deserialize<'de> for Args {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Args;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a table of argument name = type")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Args, A::Error> {
                let mut args = Vec::new();
                while let Some((name, ty)) = map.next_entry::<String, String>()? {
                    args.push((name, ty));
                }
                Ok(Args(args))
            }
        }
        deserializer.deserialize_map(Visit)
    }
}

/// `ko` — one line, Hangul, no code-looking token, placeholders only from `args`.
fn check_ko(ko: &str, file: &str, code: &str, args: &Args) {
    assert!(!ko.trim().is_empty(), "{file}.toml {code}: ko 가 비어 있음");
    assert!(!ko.contains('\n'), "{file}.toml {code}: ko 는 한 줄");
    assert!(
        ko.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "{file}.toml {code}: ko 에 한글이 없음"
    );
    check_text(ko, file, code, args);
}

/// Words the desk may not show for an unknown value (정민님 2026-10-13: say the cause — error,
/// delay, progress, which input — never a blanket "unknown"; the desk test `noVagueBlank` holds
/// the same list).
const VAGUE: [&str; 5] = ["모름", "알 수 없음", "미상", "사유 미제공", "번역 없음"];

/// Text shown on screen: no `SCREAMING_SNAKE` token, no blanket-unknown word, every
/// `{placeholder}` an argument.
fn check_text(text: &str, file: &str, code: &str, args: &Args) {
    for word in VAGUE {
        assert!(
            !text.contains(word),
            "{file}.toml {code}: '{word}' 대신 원인을(오류 · 지연 · 진행도 · 어느 입력)"
        );
    }
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        let codey = token.contains('_')
            && token.chars().any(|c| c.is_ascii_uppercase())
            && token
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        assert!(
            !codey,
            "{file}.toml {code}: 화면 글자에 코드처럼 보이는 낱말 {token} — 사람 말로"
        );
    }
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        let j = after
            .find('}')
            .unwrap_or_else(|| panic!("{file}.toml {code}: 닫히지 않은 {{"));
        let name = &after[..j];
        assert!(
            args.contains_key(name),
            "{file}.toml {code}: 자리 {{{name}}} 가 args 에 없음"
        );
        rest = &after[j + 1..];
    }
}

fn camel(text: &str) -> String {
    text.split(['_', '.'])
        .filter(|s| !s.is_empty())
        .map(|s| {
            let lower = s.to_ascii_lowercase();
            let mut c = lower.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// The constant name of a code inside its owner module.
fn const_name(code: &str) -> String {
    code.to_ascii_uppercase()
}

fn lit(s: &str) -> String {
    format!("{s:?}")
}

fn opt_lit(s: Option<&str>) -> String {
    s.map_or_else(|| "None".to_string(), |v| format!("Some({v:?})"))
}

fn generate(owners: &[OwnerFile], families: &Families, inputs: &Inputs) -> String {
    let mut g = String::new();
    let _ = writeln!(
        g,
        "// @generated by build.rs from registry/*.toml — do not edit."
    );
    // Owner enum.
    let _ = writeln!(
        g,
        "/// Who owns a reason code — one variant per `registry/<id>.toml`."
    );
    let _ = writeln!(
        g,
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]"
    );
    let _ = writeln!(g, "pub enum Owner {{");
    for o in owners {
        let _ = writeln!(g, "    /// {} (`{}`)", o.owner.ko, o.owner.id);
        let _ = writeln!(g, "    {},", camel(&o.owner.id));
    }
    let _ = writeln!(g, "}}\n");
    let _ = writeln!(g, "impl Owner {{");
    let _ = writeln!(g, "    /// Every owner, in registry order.");
    let _ = writeln!(
        g,
        "    pub const ALL: [Owner; {}] = [{}];",
        owners.len(),
        owners
            .iter()
            .map(|o| format!("Owner::{}", camel(&o.owner.id)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(g, "    /// The owner id (`registry/<id>.toml`).");
    let _ = writeln!(
        g,
        "    pub const fn id(self) -> &'static str {{\n        match self {{"
    );
    for o in owners {
        let _ = writeln!(
            g,
            "            Owner::{} => {},",
            camel(&o.owner.id),
            lit(&o.owner.id)
        );
    }
    let _ = writeln!(g, "        }}\n    }}");
    let _ = writeln!(g, "    /// The owner's Korean name.");
    let _ = writeln!(
        g,
        "    pub const fn ko(self) -> &'static str {{\n        match self {{"
    );
    for o in owners {
        let _ = writeln!(
            g,
            "            Owner::{} => {},",
            camel(&o.owner.id),
            lit(&o.owner.ko)
        );
    }
    let _ = writeln!(g, "        }}\n    }}");
    let _ = writeln!(
        g,
        "    /// The owner of an id (`None` for an id the registry does not have)."
    );
    let _ = writeln!(
        g,
        "    pub fn from_id(id: &str) -> Option<Owner> {{\n        match id {{"
    );
    for o in owners {
        let _ = writeln!(
            g,
            "            {} => Some(Owner::{}),",
            lit(&o.owner.id),
            camel(&o.owner.id)
        );
    }
    let _ = writeln!(g, "            _ => None,\n        }}\n    }}\n}}\n");

    // Families and inputs.
    let _ = writeln!(
        g,
        "pub(crate) static FAMILIES: [FamilyRow; {}] = [",
        families.family.len()
    );
    for f in &families.family {
        let _ = writeln!(
            g,
            "    FamilyRow {{ id: {}, ko: {}, detail: {} }},",
            lit(&f.id),
            lit(&f.ko),
            opt_lit(f.detail.as_deref())
        );
    }
    let _ = writeln!(g, "];\n");
    let _ = writeln!(
        g,
        "pub(crate) static INPUTS: [InputRow; {}] = [",
        inputs.input.len()
    );
    for i in &inputs.input {
        let src = i
            .source
            .iter()
            .map(|s| lit(s))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            g,
            "    InputRow {{ id: {}, ko: {}, source: &[{src}] }},",
            lit(&i.id),
            lit(&i.ko)
        );
    }
    let _ = writeln!(g, "];\n");
    let _ = writeln!(
        g,
        "pub(crate) static SOURCES: [SourceRow; {}] = [",
        inputs.source.len()
    );
    for s in &inputs.source {
        let _ = writeln!(
            g,
            "    SourceRow {{ id: {}, ko: {} }},",
            lit(&s.id),
            lit(&s.ko)
        );
    }
    let _ = writeln!(g, "];\n");

    // The one table.
    let total: usize = owners.iter().map(|o| o.reason.len()).sum();
    assert!(
        total <= usize::from(u16::MAX),
        "registry: 코드가 u16 범위를 넘음"
    );
    let _ = writeln!(g, "pub(crate) static ENTRIES: [Entry; {total}] = [");
    for o in owners {
        let owner = camel(&o.owner.id);
        for r in &o.reason {
            let measure = r
                .measure
                .iter()
                .map(|m| format!("Measure::{}", camel(m)))
                .collect::<Vec<_>>()
                .join(", ");
            let evidence = r
                .evidence
                .iter()
                .map(|e| lit(e))
                .collect::<Vec<_>>()
                .join(", ");
            let args = r
                .args
                .iter()
                .map(|(n, t)| format!("({}, {})", lit(n), lit(t)))
                .collect::<Vec<_>>()
                .join(", ");
            let aliases = r
                .aliases
                .iter()
                .map(|a| lit(a))
                .collect::<Vec<_>>()
                .join(", ");
            let markets = r
                .markets
                .iter()
                .map(|m| lit(m))
                .collect::<Vec<_>>()
                .join(", ");
            let input_state = r.input_state.as_deref().map_or_else(
                || "None".to_string(),
                |s| format!("Some(InputState::{})", camel(s)),
            );
            let retired = r.retired.as_ref().map_or_else(
                || "None".to_string(),
                |x| {
                    format!(
                        "Some(RetiredRow {{ since: {}, by: {}, why: {} }})",
                        lit(&x.since),
                        opt_lit(x.by.as_deref()),
                        lit(&x.why)
                    )
                },
            );
            let _ = writeln!(
                g,
                "    Entry {{ owner: Owner::{owner}, code: {}, ko: {}, detail: {}, kind: Kind::{}, severity: Severity::{}, family: {}, input_state: {input_state}, input: {}, measure: &[{measure}], evidence: &[{evidence}], args: &[{args}], aliases: &[{aliases}], same_as: {}, distinct: {}, markets: &[{markets}], market_note: {}, retired: {retired}, legacy: {} }},",
                lit(&r.code),
                lit(&r.ko),
                opt_lit(r.detail.as_deref()),
                camel(&r.kind),
                camel(&r.severity),
                opt_lit(r.family.as_deref()),
                opt_lit(r.input.as_deref()),
                opt_lit(r.same_as.as_deref()),
                opt_lit(r.distinct.as_deref()),
                opt_lit(r.market_note.as_deref()),
                r.legacy,
            );
        }
    }
    let _ = writeln!(g, "];\n");

    // One module per owner: a constant per code, `from_code` (codes and aliases).
    let mut index: usize = 0;
    let mut dispatch = String::new();
    for o in owners {
        let module = o.owner.id.replace('.', "_");
        let owner = camel(&o.owner.id);
        let _ = writeln!(g, "/// Codes owned by `{}` — {}.", o.owner.id, o.owner.ko);
        let _ = writeln!(g, "pub mod {module} {{");
        let _ = writeln!(g, "    use crate::Reason;");
        let mut seen = BTreeSet::new();
        let mut arms = String::new();
        for r in &o.reason {
            let name = const_name(&r.code);
            assert!(
                seen.insert(name.clone()),
                "{}.toml: 상수 이름 {name} 이 겹침(대소문자만 다른 코드)",
                o.owner.id
            );
            let _ = writeln!(g, "    /// {}", r.ko);
            let _ = writeln!(g, "    pub const {name}: Reason = Reason({index});");
            let _ = writeln!(arms, "            {} => Some({name}),", lit(&r.code));
            for a in &r.aliases {
                let _ = writeln!(arms, "            {} => Some({name}),", lit(a));
            }
            index += 1;
        }
        let _ = writeln!(
            g,
            "    /// The reason this owner writes as `code` (a code or an old spelling kept as an alias); `None` = not registered."
        );
        let _ = writeln!(
            g,
            "    pub fn from_code(code: &str) -> Option<Reason> {{\n        match code {{\n{arms}            _ => None,\n        }}\n    }}"
        );
        let _ = writeln!(g, "}}\n");
        let _ = writeln!(
            dispatch,
            "        Owner::{owner} => {module}::from_code(code),"
        );
    }
    let _ = writeln!(
        g,
        "pub(crate) fn owner_from_code(owner: Owner, code: &str) -> Option<Reason> {{\n    match owner {{\n{dispatch}    }}\n}}\n"
    );

    // Closed enums.
    let mut base = 0usize;
    for o in owners {
        if let Some(name) = &o.owner.closed {
            let _ = writeln!(
                g,
                "/// {} — a closed list (`registry/{}.toml`, order = the file's row order; new codes only at the end).",
                o.owner.ko, o.owner.id
            );
            let _ = writeln!(
                g,
                "#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]"
            );
            let _ = writeln!(g, "pub enum {name} {{");
            for r in &o.reason {
                let _ = writeln!(
                    g,
                    "    /// {}\n    #[serde(rename = {})]\n    {},",
                    r.ko,
                    lit(&r.code),
                    camel(&r.code)
                );
            }
            let _ = writeln!(g, "}}\n");
            let _ = writeln!(g, "impl {name} {{");
            let _ = writeln!(
                g,
                "    /// Every code, in registry order (the order is part of the contract)."
            );
            let _ = writeln!(
                g,
                "    pub const ALL: [{name}; {}] = [{}];",
                o.reason.len(),
                o.reason
                    .iter()
                    .map(|r| format!("{name}::{}", camel(&r.code)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let _ = writeln!(g, "    /// The contract string.");
            let _ = writeln!(
                g,
                "    pub const fn code(self) -> &'static str {{\n        match self {{"
            );
            for r in &o.reason {
                let _ = writeln!(
                    g,
                    "            {name}::{} => {},",
                    camel(&r.code),
                    lit(&r.code)
                );
            }
            let _ = writeln!(g, "        }}\n    }}");
            let _ = writeln!(g, "    /// The registry reason.");
            let _ = writeln!(
                g,
                "    pub const fn reason(self) -> Reason {{\n        match self {{"
            );
            for (k, r) in o.reason.iter().enumerate() {
                let _ = writeln!(
                    g,
                    "            {name}::{} => Reason({}),",
                    camel(&r.code),
                    base + k
                );
            }
            let _ = writeln!(g, "        }}\n    }}");
            let _ = writeln!(
                g,
                "    /// Parses a contract string; unknown input is `None`, never a default."
            );
            let _ = writeln!(
                g,
                "    pub fn from_code(code: &str) -> Option<{name}> {{\n        {name}::ALL.into_iter().find(|c| c.code() == code)\n    }}\n}}\n"
            );
            let _ = writeln!(
                g,
                "impl From<{name}> for Reason {{\n    fn from(code: {name}) -> Reason {{\n        code.reason()\n    }}\n}}\n"
            );
        }
        base += o.reason.len();
    }
    g
}
