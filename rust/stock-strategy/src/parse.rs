//! TOML parsing and source provenance. W0 implements this pass; W1 extends its
//! acceptance coverage alongside schema validation.

use sha2::{Digest, Sha256};

use crate::error::CompileError;
use crate::ir::ParsedSource;

/// Parses a document, preserving raw bytes and domain-canonical normalized text.
/// Diagnostic lines and columns are one-based; columns count Unicode characters.
pub fn parse(source: &str) -> Result<ParsedSource, CompileError> {
    let table = toml::from_str::<toml::Table>(source).map_err(|err| {
        let offset = err.span().map_or(0, |span| span.start);
        let (line, col) = location(source, offset);
        CompileError::Parse {
            line,
            col,
            msg: err.to_string(),
        }
    })?;
    // Normalization failures still belong to Parse, not to the domain-invariant
    // wrapper. A serializer failure has no source span, so it points at 1:1.
    let canonical =
        stock_domain::package::normalize_source(source).map_err(|err| CompileError::Parse {
            line: 1,
            col: 1,
            msg: err.to_string(),
        })?;
    Ok(ParsedSource {
        raw: source.to_owned(),
        canonical,
        source_hash: hex::encode(Sha256::digest(source.as_bytes())),
        table,
    })
}

fn location(source: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for (index, ch) in source.char_indices() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}
