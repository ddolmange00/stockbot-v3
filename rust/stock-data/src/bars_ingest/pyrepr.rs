//! The Python `repr()` text the collectors' messages embed (`f"{bar}"` of a key tuple,
//! `f"{entry!r}"` of a lineage entry, `f"{sorted(...)}"` of a column list). Messages reach job
//! manifests, so the text is part of the contract.

/// `str.isprintable()` for one character, as CPython decides it for the characters a key or a
/// lineage entry can plausibly hold: C0/C1 controls, the separators other than the ASCII space,
/// the format characters in common use, surrogates and unassigned private-use are not printable.
fn printable(ch: char) -> bool {
    let c = ch as u32;
    !(c < 0x20
        || (0x7f..0xa1).contains(&c)
        || c == 0xad
        || c == 0x1680
        || (0x2000..=0x200f).contains(&c)
        || (0x2028..=0x202f).contains(&c)
        || (0x205f..=0x206f).contains(&c)
        || c == 0x3000
        || c == 0xfeff
        || (0xfff9..=0xfffb).contains(&c)
        || (0xe000..=0xf8ff).contains(&c))
}

/// `repr(str)`: single quotes unless the text holds `'` and no `"`.
pub fn str_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let code = c as u32;
                if code <= 0xff {
                    out.push_str(&format!("\\x{code:02x}"));
                } else if code <= 0xffff {
                    out.push_str(&format!("\\u{code:04x}"));
                } else {
                    out.push_str(&format!("\\U{code:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `repr(list[str])`: `['a', 'b']`.
pub fn str_list_repr<S: AsRef<str>>(items: &[S]) -> String {
    let inner: Vec<String> = items.iter().map(|s| str_repr(s.as_ref())).collect();
    format!("[{}]", inner.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_escapes_like_cpython() {
        assert_eq!(str_repr("A'B"), "\"A'B\"");
        assert_eq!(str_repr("q\"'x"), "'q\"\\'x'");
        assert_eq!(str_repr("t\tz\\"), "'t\\tz\\\\'");
        assert_eq!(str_repr("삼성"), "'삼성'");
        assert_eq!(str_repr("a\u{a0}b\u{7}"), "'a\\xa0b\\x07'");
        assert_eq!(str_list_repr(&["quality"]), "['quality']");
        assert_eq!(str_list_repr::<&str>(&[]), "[]");
    }
}
