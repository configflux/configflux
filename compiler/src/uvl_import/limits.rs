// SPDX-License-Identifier: BUSL-1.1

//! The UVL parser's limits (ADR-0079 D6). An input exactly at a limit is
//! accepted; one past it is refused with the limit's name.

/// `input size`: the most bytes of input the parser reads; refused at line 1.
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;

/// `tree depth`: the most nested feature and group levels; refused at the
/// line that would exceed it.
pub const MAX_TREE_DEPTH: usize = 256;

/// `identifier length`: the most bytes in any identifier name; refused at the
/// identifier's line.
pub const MAX_IDENT_BYTES: usize = 255;

/// `expression depth`: the most nested parentheses of a constraint, counted by
/// the rule on `Expr::depth`; refused at the constraint's line.
pub const MAX_EXPR_DEPTH: usize = 64;

/// `condition length`: the most bytes of one rewritten condition; refused at
/// the constraint's or group's line.
pub const MAX_CONDITION_BYTES: u64 = 1_048_576;
