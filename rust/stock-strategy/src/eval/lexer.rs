//! Tokens of the guard grammar.
//!
//! The parser pulls one token at a time, so a refusal raised here is reported
//! only when the parser reaches it — the first refusal in source order wins.

use core::cmp::Ordering;

use stock_domain::numeric::Fixed;

use super::{Construct, EvalError, unsupported};

/// A comparison operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CompareOp {
    /// `<` `<=` `>` `>=` compare numbers only; `==` `!=` take any one type.
    pub(super) const fn is_ordering(self) -> bool {
        matches!(self, Self::Lt | Self::Le | Self::Gt | Self::Ge)
    }

    /// Whether the operator holds when `left.cmp(right) == ordering`.
    pub(super) fn holds(self, ordering: Ordering) -> bool {
        match self {
            Self::Eq => ordering == Ordering::Equal,
            Self::Ne => ordering != Ordering::Equal,
            Self::Lt => ordering == Ordering::Less,
            Self::Le => ordering != Ordering::Greater,
            Self::Gt => ordering == Ordering::Greater,
            Self::Ge => ordering != Ordering::Less,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TokenKind<'a> {
    Ident(&'a str),
    Number(Fixed),
    Str(&'a str),
    True,
    False,
    Not,
    And,
    Or,
    Compare(CompareOp),
    /// `+` `-` `*` `/`. None is an operator of the grammar; the byte is kept so
    /// the parser can tell a sign (operand position) from arithmetic.
    Arith(u8),
    LParen,
    RParen,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Token<'a> {
    pub(super) kind: TokenKind<'a>,
    /// Byte offset of the token's first byte.
    pub(super) offset: usize,
}

/// The reserved words (`registry::inputs::RESERVED_WORDS`) as tokens, matched
/// in any letter case.
const KEYWORDS: [(&str, TokenKind<'static>); 5] = [
    ("and", TokenKind::And),
    ("or", TokenKind::Or),
    ("not", TokenKind::Not),
    ("true", TokenKind::True),
    ("false", TokenKind::False),
];

pub(super) struct Lexer<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Lexer { source, pos: 0 }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.source.as_bytes().get(at).copied()
    }

    pub(super) fn next_token(&mut self) -> Result<Token<'a>, EvalError> {
        while self
            .byte(self.pos)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            self.pos += 1;
        }
        let offset = self.pos;
        let Some(byte) = self.byte(offset) else {
            return Ok(Token {
                kind: TokenKind::End,
                offset,
            });
        };
        let (kind, len) = match byte {
            b'(' => (TokenKind::LParen, 1),
            b')' => (TokenKind::RParen, 1),
            b'\'' | b'"' => return self.string(offset, byte),
            b'0'..=b'9' => return self.number(offset),
            b'=' | b'!' | b'<' | b'>' => {
                let with_equals = self.byte(offset + 1) == Some(b'=');
                match (byte, with_equals) {
                    (b'=', true) => (TokenKind::Compare(CompareOp::Eq), 2),
                    (b'!', true) => (TokenKind::Compare(CompareOp::Ne), 2),
                    (b'<', true) => (TokenKind::Compare(CompareOp::Le), 2),
                    (b'<', false) => (TokenKind::Compare(CompareOp::Lt), 1),
                    (b'>', true) => (TokenKind::Compare(CompareOp::Ge), 2),
                    (b'>', false) => (TokenKind::Compare(CompareOp::Gt), 1),
                    // A lone `=` or `!` is no operator of the grammar.
                    _ => return Err(unsupported(Construct::UnexpectedCharacter, offset)),
                }
            }
            b'+' | b'-' | b'*' | b'/' => (TokenKind::Arith(byte), 1),
            b'?' | b':' => return Err(unsupported(Construct::Conditional, offset)),
            b'.' if self
                .byte(offset + 1)
                .is_some_and(|next| next.is_ascii_digit()) =>
            {
                return Err(unsupported(Construct::MalformedNumber, offset));
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' => return Ok(self.word(offset)),
            _ => return Err(unsupported(Construct::UnexpectedCharacter, offset)),
        };
        self.pos = offset + len;
        Ok(Token { kind, offset })
    }

    /// `'…'` or `"…"`: everything up to the same quote, verbatim, no escapes.
    fn string(&mut self, start: usize, quote: u8) -> Result<Token<'a>, EvalError> {
        let body = start + 1;
        match self.source.as_bytes()[body..]
            .iter()
            .position(|&byte| byte == quote)
        {
            Some(len) => {
                self.pos = body + len + 1;
                Ok(Token {
                    kind: TokenKind::Str(&self.source[body..body + len]),
                    offset: start,
                })
            }
            None => Err(unsupported(Construct::UnterminatedString, start)),
        }
    }

    /// `[0-9]+` or `[0-9]+.[0-9]+`, refused whole when anything clings to it.
    fn number(&mut self, start: usize) -> Result<Token<'a>, EvalError> {
        let mut end = self.digits(start);
        if self.byte(end) == Some(b'.') {
            if !self.byte(end + 1).is_some_and(|byte| byte.is_ascii_digit()) {
                return Err(unsupported(Construct::MalformedNumber, start));
            }
            end = self.digits(end + 1);
        }
        match self.byte(end) {
            Some(b'.') => return Err(unsupported(Construct::MalformedNumber, start)),
            Some(b'e' | b'E') if self.exponent_follows(end + 1) => {
                return Err(unsupported(Construct::Exponent, start));
            }
            Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_' => {
                return Err(unsupported(Construct::UnitSuffix, start));
            }
            _ => {}
        }
        let text = &self.source[start..end];
        let out_of_range = || unsupported(Construct::NumberOutOfRange, start);
        let mut raw: i64 = 0;
        for digit in text.bytes().filter(u8::is_ascii_digit) {
            raw = raw
                .checked_mul(10)
                .and_then(|shifted| shifted.checked_add(i64::from(digit - b'0')))
                .ok_or_else(out_of_range)?;
        }
        let fraction_digits = text
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len());
        let scale = u8::try_from(fraction_digits).map_err(|_| out_of_range())?;
        // `Fixed::new` refuses a scale above `MAX_SCALE`.
        let value = Fixed::new(raw, scale).map_err(|_| out_of_range())?;
        self.pos = end;
        Ok(Token {
            kind: TokenKind::Number(value),
            offset: start,
        })
    }

    fn digits(&self, from: usize) -> usize {
        let mut end = from;
        while self.byte(end).is_some_and(|byte| byte.is_ascii_digit()) {
            end += 1;
        }
        end
    }

    /// After an `e` / `E`: a digit, or a sign and a digit.
    fn exponent_follows(&self, at: usize) -> bool {
        match self.byte(at) {
            Some(b'+' | b'-') => self.byte(at + 1).is_some_and(|byte| byte.is_ascii_digit()),
            Some(byte) => byte.is_ascii_digit(),
            None => false,
        }
    }

    fn word(&mut self, start: usize) -> Token<'a> {
        let mut end = start;
        while self
            .byte(end)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            end += 1;
        }
        self.pos = end;
        let word = &self.source[start..end];
        let kind = KEYWORDS
            .iter()
            .find(|(spelling, _)| word.eq_ignore_ascii_case(spelling))
            .map_or(TokenKind::Ident(word), |(_, keyword)| *keyword);
        Token {
            kind,
            offset: start,
        }
    }
}
