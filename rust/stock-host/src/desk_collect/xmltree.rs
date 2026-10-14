//! A small element tree over `quick-xml` (namespaces resolved), read as Python's
//! `xml.etree.ElementTree` reads a document for the two market-data axes that parse XML: the DART
//! `CORPCODE.xml` of `kr_earnings` and the RSS / Atom feeds of `public_figures`.
//!
//! What ElementTree gives and the axes use: a tag as `{namespace}local` (an unprefixed element
//! under no default namespace has none; an unprefixed attribute never has one), `.text` = the
//! character data before the first child (entities and CDATA resolved, line ends normalised,
//! comments and processing instructions skipped; `None` when there is none), `find(tag)` = the
//! first direct child, `.//tag` = every descendant in document order. A document that is not
//! well formed (unclosed or mismatched tags, a second root, text outside the root, an undefined
//! entity, an unbound prefix) is a `ParseError`, as expat refused it. Not reproduced: expat's
//! internal DTD subset (the feeds refuse any `<!DOCTYPE` before parsing) and its refusal of
//! character references to characters XML 1.0 forbids (`&#1;`).

use quick_xml::NsReader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;

/// One element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XmlElement {
    /// The namespace URI; `None` = no namespace.
    pub namespace: Option<String>,
    /// The local name.
    pub local: String,
    /// The attributes: namespace, local name, normalised value (`xmlns` declarations dropped).
    pub attributes: Vec<(Option<String>, String, String)>,
    /// ElementTree `.text`.
    pub text: Option<String>,
    /// The child elements in document order.
    pub children: Vec<XmlElement>,
}

impl XmlElement {
    /// Whether the tag is `{namespace}local`.
    pub fn is(&self, namespace: Option<&str>, local: &str) -> bool {
        self.local == local && self.namespace.as_deref() == namespace
    }

    /// `element.find(tag)`: the first direct child of the tag.
    pub fn find(&self, namespace: Option<&str>, local: &str) -> Option<&XmlElement> {
        self.children
            .iter()
            .find(|child| child.is(namespace, local))
    }

    /// `element.findall(".//tag")`: every descendant of the tag, in document order.
    pub fn descendants(&self, namespace: Option<&str>, local: &str) -> Vec<&XmlElement> {
        let mut out = Vec::new();
        for child in &self.children {
            child.gather(namespace, local, &mut out);
        }
        out
    }

    fn gather<'a>(&'a self, namespace: Option<&str>, local: &str, out: &mut Vec<&'a XmlElement>) {
        if self.is(namespace, local) {
            out.push(self);
        }
        for child in &self.children {
            child.gather(namespace, local, out);
        }
    }

    /// `element.get(name)` of an unprefixed attribute.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(namespace, local, _)| namespace.is_none() && local == name)
            .map(|(_, _, value)| value.as_str())
    }

    /// `element.findtext(tag)`: the first such child's text (`""` when it has none), `None`
    /// without such a child.
    pub fn findtext(&self, namespace: Option<&str>, local: &str) -> Option<String> {
        self.find(namespace, local)
            .map(|child| child.text.clone().unwrap_or_default())
    }
}

fn parse_error(detail: impl std::fmt::Display) -> String {
    format!("ParseError: {detail}")
}

fn namespace_of(resolved: ResolveResult<'_>) -> Result<Option<String>, String> {
    match resolved {
        ResolveResult::Unbound => Ok(None),
        ResolveResult::Bound(namespace) => Ok(Some(
            String::from_utf8_lossy(namespace.as_ref()).into_owned(),
        )),
        ResolveResult::Unknown(prefix) => Err(parse_error(format!(
            "unbound prefix {}",
            String::from_utf8_lossy(&prefix)
        ))),
    }
}

/// The element of a start tag (its attributes resolved while its scope is the reader's).
fn open(
    reader: &NsReader<&[u8]>,
    namespace: Option<String>,
    start: &BytesStart<'_>,
) -> Result<XmlElement, String> {
    let mut attributes = Vec::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(parse_error)?;
        let key = attribute.key.as_ref();
        if key == b"xmlns" || key.starts_with(b"xmlns:") {
            continue;
        }
        let (resolved, local) = reader.resolver().resolve_attribute(attribute.key);
        let attribute_namespace = namespace_of(resolved)?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(parse_error)?
            .into_owned();
        attributes.push((
            attribute_namespace,
            String::from_utf8_lossy(local.as_ref()).into_owned(),
            value,
        ));
    }
    Ok(XmlElement {
        namespace,
        local: String::from_utf8_lossy(start.local_name().as_ref()).into_owned(),
        attributes,
        text: None,
        children: Vec::new(),
    })
}

/// The tree builder's state.
#[derive(Default)]
struct Builder {
    stack: Vec<XmlElement>,
    root: Option<XmlElement>,
}

impl Builder {
    /// Character data: the open element's `.text` while it has no child yet (a later run is a
    /// child's tail, which no axis reads); outside the root only whitespace is allowed.
    fn data(&mut self, text: &str) -> Result<(), String> {
        match self.stack.last_mut() {
            Some(open) if open.children.is_empty() => {
                open.text.get_or_insert_with(String::new).push_str(text);
                Ok(())
            }
            Some(_) => Ok(()),
            None if text
                .chars()
                .all(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n')) =>
            {
                Ok(())
            }
            None => Err(parse_error("text outside the document element")),
        }
    }

    fn start(&mut self, element: XmlElement) -> Result<(), String> {
        if self.stack.is_empty() && self.root.is_some() {
            return Err(parse_error("junk after document element"));
        }
        self.stack.push(element);
        Ok(())
    }

    fn end(&mut self) -> Result<(), String> {
        let element = self
            .stack
            .pop()
            .ok_or_else(|| parse_error("an end tag without a start"))?;
        match self.stack.last_mut() {
            Some(parent) => parent.children.push(element),
            None => self.root = Some(element),
        }
        Ok(())
    }
}

/// `ElementTree.fromstring(text)`: the document element (module doc).
///
/// # Errors
///
/// `"ParseError: <detail>"` where expat refused the document.
pub fn parse_document(text: &str) -> Result<XmlElement, String> {
    let mut reader = NsReader::from_str(text);
    let mut builder = Builder::default();
    loop {
        let (resolved, event) = reader.read_resolved_event().map_err(parse_error)?;
        let namespace = namespace_of(resolved)?;
        match event {
            Event::Start(start) => {
                let element = open(&reader, namespace, &start)?;
                builder.start(element)?;
            }
            Event::Empty(start) => {
                let element = open(&reader, namespace, &start)?;
                builder.start(element)?;
                builder.end()?;
            }
            Event::End(_) => builder.end()?,
            Event::Text(text) => builder.data(&text.xml10_content().map_err(parse_error)?)?,
            Event::CData(data) => builder.data(&data.xml10_content().map_err(parse_error)?)?,
            Event::GeneralRef(reference) => {
                let resolved = if reference.is_char_ref() {
                    reference
                        .resolve_char_ref()
                        .map_err(parse_error)?
                        .map(String::from)
                } else {
                    let name = reference.decode().map_err(parse_error)?;
                    resolve_xml_entity(&name).map(str::to_owned)
                };
                let text = resolved.ok_or_else(|| parse_error("undefined entity"))?;
                builder.data(&text)?;
            }
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
            Event::Eof => break,
        }
    }
    if !builder.stack.is_empty() {
        return Err(parse_error("unclosed token"));
    }
    builder.root.ok_or_else(|| parse_error("no element found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Namespaces, `.text` before the first child, entities and CDATA, `find` / `.//`, and the
    /// documents expat refuses.
    #[test]
    fn the_tree_elementtree_reads() {
        let root = parse_document(
            "\u{feff}<?xml version=\"1.0\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><entry><title>A &amp; B<!-- c --> \
             &#x41;<![CDATA[<i>x</i>]]><sub/>tail</title><link href=\"https://a.example/1\"/>\
             <dc:date>2026</dc:date></entry></feed>",
        )
        .expect("parsed");
        let atom = Some("http://www.w3.org/2005/Atom");
        assert!(root.is(atom, "feed"));
        let entries = root.descendants(atom, "entry");
        assert_eq!(entries.len(), 1);
        let entry = entries[0];
        assert_eq!(
            entry.find(atom, "title").and_then(|t| t.text.as_deref()),
            Some("A & B A<i>x</i>")
        );
        assert_eq!(
            entry.find(atom, "link").and_then(|l| l.attribute("href")),
            Some("https://a.example/1")
        );
        assert_eq!(
            entry.findtext(Some("http://purl.org/dc/elements/1.1/"), "date"),
            Some("2026".to_owned())
        );
        assert!(root.descendants(None, "entry").is_empty());
        for broken in [
            "<a><b></a>",
            "<a></a><b/>",
            "<a>&nope;</a>",
            "<x:a/>",
            "<a>",
            "text<a/>",
            "",
        ] {
            assert!(parse_document(broken).is_err(), "{broken:?}");
        }
    }
}
