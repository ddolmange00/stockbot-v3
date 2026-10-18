//! An inline-XBRL document as the Python research reader parses it (`sec_research._InlineXbrl`
//! over [`super::html`]): its contexts, units and `ix:nonFraction` facts with where each fact
//! starts (`line:L|column:C`), the namespace declarations in scope at each element, the
//! document's declarations (last one per prefix) and the checks the reader keeps — a prefix
//! declared with two URIs, a structural tag whose prefix is not bound to the XBRL namespace of
//! that tag, a context or unit id seen twice, a context field seen twice, a typed dimension, a
//! divide unit.
//!
//! * Every element but the HTML void ones opens a namespace scope: its parent's declarations plus
//!   its own `xmlns:<prefix>` attributes; an end tag closes the latest open element of its name
//!   and everything opened after it.
//! * Text goes to every open fact (an `ix:exclude` hides it) and to the open capture (an explicit
//!   member, a period date, the entity identifier, a unit measure).
//! * Tag and attribute names compare lower case (Python `casefold` of the parser's `lower`;
//!   SEC names are ASCII — module assumption of [`super::html`]).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::html::{Handled, Handler, Raised, parse};
use crate::py_compat::py_strip;

/// The inline XBRL namespaces (`_INLINE_NAMESPACES`).
pub const INLINE_NAMESPACES: [&str; 2] = [
    "http://www.xbrl.org/2008/inlineXBRL",
    "http://www.xbrl.org/2013/inlineXBRL",
];
/// The XBRL dimensions namespace.
pub const XBRLDI: &str = "http://xbrl.org/2006/xbrldi";
/// The XBRL instance namespace.
pub const XBRLI: &str = "http://www.xbrl.org/2003/instance";

/// The HTML void elements: no end tag, no scope.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The namespaces a structural tag's prefix must be bound to (`_XBRL_TAG_NAMESPACES`), by its
/// local name.
fn structural(local: &str) -> Option<&'static [&'static str]> {
    match local {
        "nonfraction" | "exclude" => Some(&INLINE_NAMESPACES),
        "explicitmember" | "typedmember" => Some(&[XBRLDI]),
        "context" | "unit" | "measure" | "divide" | "identifier" | "startdate" | "enddate"
        | "instant" => Some(&[XBRLI]),
        _ => None,
    }
}

/// Prefix → URI declared at an element and its ancestors.
pub type Scope = Rc<HashMap<String, String>>;

/// One `xbrli:context`.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// `id`.
    pub id: String,
    /// The explicit members' text, in order.
    pub members: Vec<String>,
    /// The explicit members' `dimension` attributes, in order (`""` when absent).
    pub axes: Vec<String>,
    /// (axis, member) of each explicit member closed.
    pub pairs: Vec<(String, String)>,
    /// The scope at each explicit member's start tag.
    pub qname_bindings: Vec<Scope>,
    /// It has a typed member.
    pub unsupported_typed_dimension: bool,
    /// The identifier's `scheme` (`None` when absent or no identifier).
    pub entity_scheme: Option<String>,
    /// `startDate`.
    pub startdate: Option<String>,
    /// `endDate`.
    pub enddate: Option<String>,
    /// `instant`.
    pub instant: Option<String>,
    /// The entity identifier.
    pub identifier: Option<String>,
    /// A measure captured into the context (a unit closed before its measure).
    pub measure: Option<String>,
    /// A captured field seen twice.
    pub duplicate_fields: bool,
    /// Its id was seen before (the earlier context is replaced).
    pub duplicate: bool,
}

/// One `xbrli:unit`.
#[derive(Clone, Debug, Default)]
pub struct Unit {
    /// `id`.
    pub id: String,
    /// Its measures: `{uri}local` when the prefix is declared, else as written.
    pub measures: Vec<String>,
    /// It has a `divide`.
    pub divided: bool,
    /// Its id was seen before.
    pub duplicate: bool,
}

/// One `ix:nonFraction`.
#[derive(Clone, Debug)]
pub struct Fact {
    /// Its attributes (names lower case, the last of a repeated name), in first-seen order.
    pub attrs: Vec<(String, String)>,
    /// Its start tag's line (1-based).
    pub line: usize,
    /// Its start tag's column (0-based, code points).
    pub column: usize,
    /// The scope at its start tag.
    pub scope: Scope,
    /// Its text, stripped (`str.strip()`).
    pub text: String,
}

impl Fact {
    /// Attribute `name` (lower case).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// `line:L|column:C`.
    pub fn locator(&self) -> String {
        format!("line:{}|column:{}", self.line, self.column)
    }
}

/// The parsed document.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    /// Contexts by id (the last of a repeated id).
    pub contexts: HashMap<String, Context>,
    /// Facts in the order their end tags close.
    pub facts: Vec<Fact>,
    /// Units by id (the last of a repeated id).
    pub units: HashMap<String, Unit>,
    /// The document's declarations, prefix (lower case) → the last URI.
    pub namespaces: HashMap<String, String>,
    /// Prefixes declared with two URIs.
    pub ambiguous_namespaces: HashSet<String>,
    /// A structural tag's prefix is not bound to its namespace.
    pub invalid_structural_namespace: bool,
}

/// What is being captured: the field and its text so far.
#[derive(Clone, Debug)]
struct Capture {
    name: &'static str,
    text: String,
}

#[derive(Default)]
struct Reader {
    scan: Scan,
    stack: Vec<(String, Scope)>,
    unit: Option<Unit>,
    context: Option<Context>,
    capture: Option<Capture>,
    open: Vec<Fact>,
    excluded: usize,
}

/// `attributes = {key.casefold(): str(value or "")}`: the last value of a name, at its first
/// position.
fn attribute_map(attrs: &[(String, Option<String>)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(attrs.len());
    for (key, value) in attrs {
        let key = key.to_lowercase();
        let value = value.clone().unwrap_or_default();
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => out.push((key, value)),
        }
    }
    out
}

fn get<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

impl Handler for Reader {
    fn start(
        &mut self,
        tag: &str,
        attrs: &[(String, Option<String>)],
        line: usize,
        column: usize,
    ) -> Handled {
        let name = tag.to_lowercase();
        let attributes = attribute_map(attrs);
        let parent = self.stack.last().map(|(_, scope)| scope.clone());
        let declared: Vec<(&str, &str)> = attrs
            .iter()
            .filter_map(|(key, value)| {
                key.strip_prefix("xmlns:")
                    .map(|prefix| (prefix, value.as_deref().unwrap_or("")))
            })
            .collect();
        let scope: Scope = match (parent, declared.is_empty()) {
            (Some(parent), true) => parent,
            (parent, _) => {
                let mut own = parent.map(|p| (*p).clone()).unwrap_or_default();
                for (prefix, uri) in declared {
                    own.insert(prefix.to_string(), uri.to_string());
                }
                Rc::new(own)
            }
        };
        if !VOID.contains(&name.as_str()) {
            self.stack.push((name.clone(), scope.clone()));
        }
        for (key, value) in &attributes {
            if let Some(prefix) = key.strip_prefix("xmlns:") {
                if self
                    .scan
                    .namespaces
                    .get(prefix)
                    .is_some_and(|held| held != value)
                {
                    self.scan.ambiguous_namespaces.insert(prefix.to_string());
                }
                self.scan
                    .namespaces
                    .insert(prefix.to_string(), value.clone());
            }
        }
        if let Some((prefix, local)) = name.split_once(':')
            && let Some(expected) = structural(local)
            && !self
                .scan
                .namespaces
                .get(prefix)
                .is_some_and(|uri| expected.contains(&uri.as_str()))
        {
            self.scan.invalid_structural_namespace = true;
        }
        if name.ends_with(":context") {
            self.context = Some(Context {
                id: get(&attributes, "id").unwrap_or("").to_string(),
                ..Context::default()
            });
        } else if let Some(context) = self.context.as_mut()
            && name.ends_with(":explicitmember")
        {
            self.capture = Some(Capture {
                name: "member",
                text: String::new(),
            });
            context
                .axes
                .push(get(&attributes, "dimension").unwrap_or("").to_string());
            context.qname_bindings.push(scope.clone());
        } else if let Some(context) = self.context.as_mut()
            && name.ends_with(":typedmember")
        {
            context.unsupported_typed_dimension = true;
        } else if self.context.is_some()
            && (name.ends_with(":startdate")
                || name.ends_with(":enddate")
                || name.ends_with(":instant"))
        {
            let field = match name.rsplit(':').next().unwrap_or("") {
                "startdate" => "startdate",
                "enddate" => "enddate",
                _ => "instant",
            };
            self.capture = Some(Capture {
                name: field,
                text: String::new(),
            });
        } else if let Some(context) = self.context.as_mut()
            && name.ends_with(":identifier")
        {
            context.entity_scheme = get(&attributes, "scheme").map(str::to_string);
            self.capture = Some(Capture {
                name: "identifier",
                text: String::new(),
            });
        } else if name.ends_with(":nonfraction") {
            self.open.push(Fact {
                attrs: attributes,
                line,
                column,
                scope,
                text: String::new(),
            });
        } else if name.ends_with(":unit") {
            self.unit = Some(Unit {
                id: get(&attributes, "id").unwrap_or("").to_string(),
                ..Unit::default()
            });
        } else if self.unit.is_some() && name.ends_with(":measure") {
            self.capture = Some(Capture {
                name: "measure",
                text: String::new(),
            });
        } else if let Some(unit) = self.unit.as_mut()
            && name.ends_with(":divide")
        {
            unit.divided = true;
        } else if name.ends_with(":exclude") {
            self.excluded += 1;
        }
        Ok(())
    }

    fn data(&mut self, text: &str) -> Handled {
        if let Some(capture) = self.capture.as_mut() {
            capture.text.push_str(text);
        }
        if self.excluded == 0 {
            for fact in &mut self.open {
                fact.text.push_str(text);
            }
        }
        Ok(())
    }

    fn end(&mut self, tag: &str) -> Handled {
        let name = tag.to_lowercase();
        if let Some(index) = self.stack.iter().rposition(|(open, _)| *open == name) {
            self.stack.truncate(index);
        }
        let closes = self.capture.as_ref().is_some_and(|capture| {
            name.ends_with(&format!(":{}", capture.name))
                || (capture.name == "member" && name.ends_with(":explicitmember"))
        });
        if closes && let Some(capture) = self.capture.take() {
            let value = py_strip(&capture.text).to_string();
            if capture.name == "measure"
                && let Some(unit) = self.unit.as_mut()
            {
                let measure = match value.split_once(':') {
                    Some((prefix, local)) => match self.scan.namespaces.get(&prefix.to_lowercase())
                    {
                        Some(uri) if !uri.is_empty() => format!("{{{uri}}}{local}"),
                        _ => value.clone(),
                    },
                    None => value.clone(),
                };
                unit.measures.push(measure);
            } else if let Some(context) = self.context.as_mut() {
                if capture.name == "member" {
                    let Some(axis) = context.axes.last().cloned() else {
                        return Err(Raised::new("IndexError", "list index out of range"));
                    };
                    context.members.push(value.clone());
                    context.pairs.push((axis, value));
                } else {
                    let slot = match capture.name {
                        "startdate" => &mut context.startdate,
                        "enddate" => &mut context.enddate,
                        "instant" => &mut context.instant,
                        "identifier" => &mut context.identifier,
                        _ => &mut context.measure,
                    };
                    let seen = slot.is_some();
                    *slot = Some(value);
                    if seen {
                        context.duplicate_fields = true;
                    }
                }
            }
        }
        if !self.open.is_empty()
            && name.ends_with(":nonfraction")
            && let Some(mut fact) = self.open.pop()
        {
            fact.text = py_strip(&fact.text).to_string();
            self.scan.facts.push(fact);
        }
        if name.ends_with(":exclude") {
            self.excluded = self.excluded.saturating_sub(1);
        }
        if self.context.is_some()
            && name.ends_with(":context")
            && let Some(mut context) = self.context.take()
            && !context.id.is_empty()
        {
            if self.scan.contexts.contains_key(&context.id) {
                context.duplicate = true;
            }
            self.scan.contexts.insert(context.id.clone(), context);
        }
        if self.unit.is_some()
            && name.ends_with(":unit")
            && let Some(mut unit) = self.unit.take()
        {
            if self.scan.units.contains_key(&unit.id) {
                unit.duplicate = true;
            }
            if !unit.id.is_empty() {
                self.scan.units.insert(unit.id.clone(), unit);
            }
        }
        Ok(())
    }
}

/// `document` parsed (module doc).
///
/// # Errors
///
/// What the Python parser raises on it ([`Raised`]): a marked section it cannot read, an
/// explicit member closed in a context that opened none.
pub fn scan(document: &str) -> std::result::Result<Scan, Raised> {
    let mut reader = Reader::default();
    parse(document, &mut reader)?;
    Ok(reader.scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"<html xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:xbrldi="http://xbrl.org/2006/xbrldi"
 xmlns:ix="http://www.xbrl.org/2013/inlineXBRL" xmlns:iso4217="http://www.xbrl.org/2003/iso4217"><body>
<xbrli:unit id="u"><xbrli:measure> iso4217:USD </xbrli:measure></xbrli:unit>
<xbrli:context id="c"><xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">1</xbrli:identifier></xbrli:entity>
<xbrli:period><xbrli:instant>2026-03-31</xbrli:instant></xbrli:period>
<xbrli:scenario><xbrldi:explicitMember dimension="a:ProductAxis" xmlns:a="urn:a">a:X</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
<p><ix:nonFraction name="a:Sales" contextRef="c" unitRef="u">1<ix:exclude>n</ix:exclude><ix:nonFraction name="a:Revenue" contextRef="c">2</ix:nonFraction></ix:nonFraction></p>
</body></html>"#;

    #[test]
    fn contexts_units_and_nested_facts() {
        let scan = scan(DOC).expect("scan");
        let unit = &scan.units["u"];
        assert_eq!(unit.measures, ["{http://www.xbrl.org/2003/iso4217}USD"]);
        let context = &scan.contexts["c"];
        assert_eq!(
            context.pairs,
            [("a:ProductAxis".to_string(), "a:X".to_string())]
        );
        assert_eq!(
            context.qname_bindings[0].get("a").map(String::as_str),
            Some("urn:a")
        );
        assert_eq!(context.instant.as_deref(), Some("2026-03-31"));
        assert_eq!(
            context.entity_scheme.as_deref(),
            Some("http://www.sec.gov/CIK")
        );
        // The inner fact closes first; the outer keeps both texts but the excluded note.
        let texts: Vec<&str> = scan.facts.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(texts, ["2", "12"]);
        assert_eq!(scan.facts[1].locator(), "line:7|column:3");
        assert!(!scan.invalid_structural_namespace && scan.ambiguous_namespaces.is_empty());
    }
}
