//! Recursive descent over [`super::lexer`], one token of lookahead. Builds the
//! syntax tree and records each identifier at its first appearance.

use std::collections::BTreeMap;

use super::lexer::{CompareOp, Lexer, Token, TokenKind};
use super::value::Value;
use super::{Construct, EvalError, MAX_NESTING, unsupported};

/// Syntax tree of one guard.
///
/// `AND` and `OR` are n-ary, so a flat chain adds no depth. Every `offset` is
/// the byte where the node's text starts — a parenthesized node starts at its
/// `(`. `Input::slot` indexes the program's sorted inputs once
/// [`Parsed::into_sorted_root`] has run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Literal {
        value: Value,
        offset: usize,
    },
    Input {
        slot: usize,
        offset: usize,
    },
    Not {
        operand: Box<Node>,
        offset: usize,
    },
    And {
        operands: Vec<Node>,
        offset: usize,
    },
    Or {
        operands: Vec<Node>,
        offset: usize,
    },
    Compare {
        op: CompareOp,
        /// Byte offset of the operator, where a comparison-time refusal points.
        op_offset: usize,
        left: Box<Node>,
        right: Box<Node>,
        offset: usize,
    },
}

impl Node {
    pub(super) fn offset(&self) -> usize {
        match self {
            Self::Literal { offset, .. }
            | Self::Input { offset, .. }
            | Self::Not { offset, .. }
            | Self::And { offset, .. }
            | Self::Or { offset, .. }
            | Self::Compare { offset, .. } => *offset,
        }
    }

    fn offset_mut(&mut self) -> &mut usize {
        match self {
            Self::Literal { offset, .. }
            | Self::Input { offset, .. }
            | Self::Not { offset, .. }
            | Self::And { offset, .. }
            | Self::Or { offset, .. }
            | Self::Compare { offset, .. } => offset,
        }
    }

    /// Re-points every input at `rank[slot]`.
    fn remap(&mut self, rank: &[usize]) {
        match self {
            Self::Literal { .. } => {}
            Self::Input { slot, .. } => *slot = rank[*slot],
            Self::Not { operand, .. } => operand.remap(rank),
            Self::And { operands, .. } | Self::Or { operands, .. } => {
                for operand in operands {
                    operand.remap(rank);
                }
            }
            Self::Compare { left, right, .. } => {
                left.remap(rank);
                right.remap(rank);
            }
        }
    }
}

/// A parsed guard whose `Input::slot`s index `names`.
pub(super) struct Parsed<'a> {
    root: Node,
    /// Every identifier once, in order of first appearance, with the offset of
    /// that first appearance.
    pub(super) names: Vec<(&'a str, usize)>,
    /// `names` keyed by identifier; iterating it visits the names sorted.
    index: BTreeMap<&'a str, usize>,
}

impl Parsed<'_> {
    /// For each name in sorted order, its index in `names`.
    pub(super) fn sorted(&self) -> Vec<usize> {
        self.index.values().copied().collect()
    }

    /// The tree with every `Input::slot` re-pointed from order of first
    /// appearance to sorted order.
    pub(super) fn into_sorted_root(self) -> Node {
        let mut rank = vec![0; self.names.len()];
        for (sorted, &first) in self.index.values().enumerate() {
            rank[first] = sorted;
        }
        let mut root = self.root;
        root.remap(&rank);
        root
    }
}

/// Parses one guard. The first refusal in source order is returned.
pub(super) fn parse(source: &str) -> Result<Parsed<'_>, EvalError> {
    let mut parser = Parser {
        lexer: Lexer::new(source),
        lookahead: None,
        depth: 0,
        names: Vec::new(),
        index: BTreeMap::new(),
    };
    if parser.peek()?.kind == TokenKind::End {
        return Err(unsupported(Construct::EmptyExpression, 0));
    }
    let root = parser.or()?;
    let token = parser.advance()?;
    if token.kind != TokenKind::End {
        return Err(after_operand(token));
    }
    Ok(Parsed {
        root,
        names: parser.names,
        index: parser.index,
    })
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    lookahead: Option<Token<'a>>,
    /// Open parentheses plus `NOT`s being parsed, bounded by [`MAX_NESTING`].
    depth: usize,
    /// Identifiers in order of first appearance.
    names: Vec<(&'a str, usize)>,
    /// Index of each identifier in `names`.
    index: BTreeMap<&'a str, usize>,
}

impl<'a> Parser<'a> {
    fn peek(&mut self) -> Result<Token<'a>, EvalError> {
        if let Some(token) = self.lookahead {
            return Ok(token);
        }
        let token = self.lexer.next_token()?;
        self.lookahead = Some(token);
        Ok(token)
    }

    fn advance(&mut self) -> Result<Token<'a>, EvalError> {
        match self.lookahead.take() {
            Some(token) => Ok(token),
            None => self.lexer.next_token(),
        }
    }

    fn or(&mut self) -> Result<Node, EvalError> {
        let first = self.and()?;
        if self.peek()?.kind != TokenKind::Or {
            return Ok(first);
        }
        let offset = first.offset();
        let mut operands = vec![first];
        while self.peek()?.kind == TokenKind::Or {
            self.advance()?;
            operands.push(self.and()?);
        }
        Ok(Node::Or { operands, offset })
    }

    fn and(&mut self) -> Result<Node, EvalError> {
        let first = self.not()?;
        if self.peek()?.kind != TokenKind::And {
            return Ok(first);
        }
        let offset = first.offset();
        let mut operands = vec![first];
        while self.peek()?.kind == TokenKind::And {
            self.advance()?;
            operands.push(self.not()?);
        }
        Ok(Node::And { operands, offset })
    }

    fn not(&mut self) -> Result<Node, EvalError> {
        let token = self.peek()?;
        if token.kind != TokenKind::Not {
            return self.comparison();
        }
        self.advance()?;
        self.enter(token.offset)?;
        let operand = self.not()?;
        self.depth -= 1;
        Ok(Node::Not {
            operand: Box::new(operand),
            offset: token.offset,
        })
    }

    fn comparison(&mut self) -> Result<Node, EvalError> {
        let left = self.operand()?;
        let token = self.peek()?;
        let TokenKind::Compare(op) = token.kind else {
            return Ok(left);
        };
        self.advance()?;
        let right = self.operand()?;
        let next = self.peek()?;
        if matches!(next.kind, TokenKind::Compare(_)) {
            return Err(unsupported(Construct::ComparisonChain, next.offset));
        }
        let offset = left.offset();
        Ok(Node::Compare {
            op,
            op_offset: token.offset,
            left: Box::new(left),
            right: Box::new(right),
            offset,
        })
    }

    fn operand(&mut self) -> Result<Node, EvalError> {
        let token = self.advance()?;
        let offset = token.offset;
        match token.kind {
            TokenKind::Number(number) => Ok(Node::Literal {
                value: Value::Number(number),
                offset,
            }),
            TokenKind::Str(text) => Ok(Node::Literal {
                value: Value::Code(text.to_owned()),
                offset,
            }),
            TokenKind::True => Ok(Node::Literal {
                value: Value::Bool(true),
                offset,
            }),
            TokenKind::False => Ok(Node::Literal {
                value: Value::Bool(false),
                offset,
            }),
            TokenKind::Ident(name) => {
                if self.peek()?.kind == TokenKind::LParen {
                    return Err(unsupported(Construct::FunctionCall, offset));
                }
                Ok(Node::Input {
                    slot: self.slot(name, offset),
                    offset,
                })
            }
            TokenKind::LParen => {
                self.enter(offset)?;
                let mut inner = self.or()?;
                let close = self.advance()?;
                self.depth -= 1;
                match close.kind {
                    TokenKind::RParen => {
                        *inner.offset_mut() = offset;
                        Ok(inner)
                    }
                    TokenKind::End => Err(unsupported(Construct::UnbalancedParenthesis, offset)),
                    _ => Err(after_operand(close)),
                }
            }
            TokenKind::Arith(b'+' | b'-') => Err(unsupported(Construct::Sign, offset)),
            TokenKind::Arith(_) => Err(unsupported(Construct::Arithmetic, offset)),
            TokenKind::Not
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::Compare(_)
            | TokenKind::RParen
            | TokenKind::End => Err(unsupported(Construct::ExpectedOperand, offset)),
        }
    }

    fn enter(&mut self, offset: usize) -> Result<(), EvalError> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(unsupported(Construct::NestingTooDeep, offset));
        }
        Ok(())
    }

    /// The slot of `name`, recording it at its first appearance.
    fn slot(&mut self, name: &'a str, offset: usize) -> usize {
        let next = self.names.len();
        let slot = *self.index.entry(name).or_insert(next);
        if slot == next {
            self.names.push((name, offset));
        }
        slot
    }
}

/// The refusal for a token that follows a complete operand where only an
/// operator, a `)` or the end may. A comparison operator never gets here:
/// [`Parser::comparison`] refuses a second one as `COMPARISON_CHAIN` first.
fn after_operand(token: Token<'_>) -> EvalError {
    let what = match token.kind {
        TokenKind::Arith(_) => Construct::Arithmetic,
        TokenKind::Ident(word) if word.eq_ignore_ascii_case("in") => Construct::Membership,
        TokenKind::RParen => Construct::UnbalancedParenthesis,
        _ => Construct::MissingOperator,
    };
    unsupported(what, token.offset)
}
