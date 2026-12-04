// SPDX-License-Identifier: BUSL-1.1

//! Design section 5: constraint tokens and the precedence-climbing parser.

use std::collections::HashSet;

use super::limits::MAX_EXPR_DEPTH;
use super::text::{check_ident, is_blank, read_identifier};
use super::{limit, unsupported, UvlRefusal};

/// A parsed constraint. `&` and `|` chains are one n-ary node; source
/// parentheses are kept as `Group`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Feature(String),
    Not(Box<Expr>),
    Group(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Implies(Box<Expr>, Box<Expr>),
    Equiv(Box<Expr>, Box<Expr>),
}

impl Expr {
    /// The nesting depth, which is the parenthesis depth of the text a
    /// rewrite of this expression would print: `Feature` 0; `Not`, `Group`
    /// and `Implies` 1 + the deepest operand; `Equiv` 2 + the deepest operand;
    /// `And` and `Or` the deepest operand.
    pub fn depth(&self) -> usize {
        match self {
            Expr::Feature(_) => 0,
            Expr::Not(e) | Expr::Group(e) => 1 + e.depth(),
            Expr::Implies(a, b) => 1 + a.depth().max(b.depth()),
            Expr::Equiv(a, b) => 2 + a.depth().max(b.depth()),
            Expr::And(v) | Expr::Or(v) => v.iter().map(Expr::depth).max().unwrap_or(0),
        }
    }

    /// Whether the expression names a feature outside `known`.
    pub(super) fn names_unknown(&self, known: &HashSet<String>) -> bool {
        match self {
            Expr::Feature(name) => !known.contains(name),
            Expr::Not(e) | Expr::Group(e) => e.names_unknown(known),
            Expr::Implies(a, b) | Expr::Equiv(a, b) => {
                a.names_unknown(known) || b.names_unknown(known)
            }
            Expr::And(v) | Expr::Or(v) => v.iter().any(|e| e.names_unknown(known)),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Tok {
    Ident(String),
    LParen,
    RParen,
    Not,
    And,
    Or,
    Implies,
    Equiv,
}

/// Read every token of a constraint; the first refused token decides.
fn tokenize(body: &str, line: usize) -> Result<Vec<Tok>, UvlRefusal> {
    let mut toks = Vec::new();
    let mut rest = body.trim_start_matches(is_blank);
    while !rest.is_empty() {
        if let Some((name, tail)) = read_identifier(rest) {
            check_ident(name, line)?;
            if tail.trim_start_matches(is_blank).starts_with('(') {
                return Err(unsupported(line, "aggregate expression"));
            }
            toks.push(Tok::Ident(name.to_string()));
            rest = tail;
        } else {
            let (tok, len) = symbol(rest, line)?;
            toks.push(tok);
            rest = &rest[len..];
        }
        rest = rest.trim_start_matches(is_blank);
    }
    Ok(toks)
}

/// One operator, bracket or refused symbol off the front of `rest`; the token
/// and its byte length.
fn symbol(rest: &str, line: usize) -> Result<(Tok, usize), UvlRefusal> {
    const COMPARISONS: [&str; 7] = ["==", "!=", "<=", ">=", "<", ">", "="];
    // `<=>` and `=>` first, so the comparison forms never swallow them.
    for (text, tok) in [("<=>", Tok::Equiv), ("=>", Tok::Implies)] {
        if rest.starts_with(text) {
            return Ok((tok, text.len()));
        }
    }
    if COMPARISONS.iter().any(|op| rest.starts_with(op)) {
        return Err(unsupported(line, "comparison expression"));
    }
    let first = rest.chars().next().unwrap_or(' ');
    match first {
        '(' => Ok((Tok::LParen, 1)),
        ')' => Ok((Tok::RParen, 1)),
        '!' => Ok((Tok::Not, 1)),
        '&' => Ok((Tok::And, 1)),
        '|' => Ok((Tok::Or, 1)),
        '+' | '-' | '*' | '/' => Err(unsupported(line, "arithmetic expression")),
        _ => Err(unsupported(line, "unexpected token")),
    }
}

/// An expression with its nesting depth, computed as the nodes are built.
type Node = (Expr, usize);

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    /// Open `!` and `(` right now; bounds the recursion.
    open: usize,
    line: usize,
}

/// Parse one constraint line (`body` has no leading or trailing blanks).
pub(super) fn parse_constraint(body: &str, line: usize) -> Result<Expr, UvlRefusal> {
    let toks = tokenize(body, line)?;
    let mut parser = Parser {
        toks,
        pos: 0,
        open: 0,
        line,
    };
    let (expr, _) = parser.equiv()?;
    if parser.pos != parser.toks.len() {
        return Err(parser.unexpected());
    }
    Ok(expr)
}

impl Parser {
    fn unexpected(&self) -> UvlRefusal {
        unsupported(self.line, "unexpected token")
    }

    fn peek_is(&self, tok: &Tok) -> bool {
        self.toks.get(self.pos) == Some(tok)
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        let found = self.peek_is(tok);
        if found {
            self.pos += 1;
        }
        found
    }

    /// Refuse a depth past `MAX_EXPR_DEPTH`.
    fn checked(&self, depth: usize) -> Result<usize, UvlRefusal> {
        if depth > MAX_EXPR_DEPTH {
            return Err(limit(self.line, "expression depth"));
        }
        Ok(depth)
    }

    /// Count one more open `!` or `(`, refusing the one that passes the limit.
    fn enter(&mut self) -> Result<(), UvlRefusal> {
        self.checked(self.open + 1)?;
        self.open += 1;
        Ok(())
    }

    fn equiv(&mut self) -> Result<Node, UvlRefusal> {
        let mut left = self.implies()?;
        while self.eat(&Tok::Equiv) {
            let right = self.implies()?;
            let depth = self.checked(2 + left.1.max(right.1))?;
            left = (Expr::Equiv(Box::new(left.0), Box::new(right.0)), depth);
        }
        Ok(left)
    }

    fn implies(&mut self) -> Result<Node, UvlRefusal> {
        let mut left = self.or()?;
        while self.eat(&Tok::Implies) {
            let right = self.or()?;
            let depth = self.checked(1 + left.1.max(right.1))?;
            left = (Expr::Implies(Box::new(left.0), Box::new(right.0)), depth);
        }
        Ok(left)
    }

    fn or(&mut self) -> Result<Node, UvlRefusal> {
        self.chain(&Tok::Or, Parser::and, Expr::Or)
    }

    fn and(&mut self) -> Result<Node, UvlRefusal> {
        self.chain(&Tok::And, Parser::unary, Expr::And)
    }

    /// `operand (op operand)*` as one n-ary node when there is more than one.
    fn chain(
        &mut self,
        op: &Tok,
        operand: fn(&mut Parser) -> Result<Node, UvlRefusal>,
        build: fn(Vec<Expr>) -> Expr,
    ) -> Result<Node, UvlRefusal> {
        let first = operand(self)?;
        if !self.peek_is(op) {
            return Ok(first);
        }
        let mut depth = first.1;
        let mut operands = vec![first.0];
        while self.eat(op) {
            let next = operand(self)?;
            depth = depth.max(next.1);
            operands.push(next.0);
        }
        Ok((build(operands), depth))
    }

    fn unary(&mut self) -> Result<Node, UvlRefusal> {
        if !self.eat(&Tok::Not) {
            return self.primary();
        }
        self.enter()?;
        let (inner, depth) = self.unary()?;
        self.open -= 1;
        let depth = self.checked(1 + depth)?;
        Ok((Expr::Not(Box::new(inner)), depth))
    }

    fn primary(&mut self) -> Result<Node, UvlRefusal> {
        if self.eat(&Tok::LParen) {
            self.enter()?;
            let (inner, depth) = self.equiv()?;
            if !self.eat(&Tok::RParen) {
                return Err(self.unexpected());
            }
            self.open -= 1;
            let depth = self.checked(1 + depth)?;
            return Ok((Expr::Group(Box::new(inner)), depth));
        }
        match self.toks.get_mut(self.pos) {
            Some(Tok::Ident(name)) => {
                let name = std::mem::take(name);
                self.pos += 1;
                Ok((Expr::Feature(name), 0))
            }
            _ => Err(self.unexpected()),
        }
    }
}
