// SPDX-License-Identifier: BUSL-1.1

//! Canonical clause lowering of a parsed condition model (ADR-0077 D2;
//! `docs/design/sat-floor-engine.md`, sections 2 and 3).
//!
//! Symbol `i` of the index is variable `i`; auxiliaries are numbered from the
//! symbol count upward in creation order, across all groups. A literal is
//! coded `var << 1 | neg`, so its complement flips the low bit. The result is
//! a pure function of the expression list and the symbol index.

use super::{symbol_name, ConditionExpr};
use crate::conditions::{ConditionPredicate, ConditionPredicateOp};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};

/// The clauses one asserted condition lowers to. `roster_index` is the
/// condition's position in the constraint block, `None` outside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClauseGroup {
    pub(super) roster_index: Option<u32>,
    pub(super) clauses: Vec<Vec<u32>>,
}

/// The clause form of a whole condition model: one group per expression, in
/// list order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClauseModel {
    pub(super) symbol_count: u32,
    pub(super) aux_count: u32,
    pub(super) groups: Vec<ClauseGroup>,
}

/// Largest clause section the lowering produces: the solver's per-file read
/// limit, so no artifact is written that the loader would refuse to read.
pub(super) const CLAUSE_SECTION_LIMIT_BYTES: u64 = 1 << 30;

/// Lower the flat list `parse_condition_model` returns (the symbol-universe
/// clauses, then the constraints, then the cardinality conjuncts) into clause
/// groups. `clause_count` and `constraint_count` are the lengths of the first
/// two blocks; `index` maps a symbol name to its variable.
pub(super) fn lower_condition_model(
    exprs: &[ConditionExpr],
    clause_count: usize,
    constraint_count: usize,
    index: &BTreeMap<String, u32>,
) -> Result<ClauseModel> {
    lower_within(exprs, clause_count, constraint_count, index, CLAUSE_SECTION_LIMIT_BYTES)
}

/// [`lower_condition_model`] against an explicit size limit on the serialized
/// clause section. The size is checked as each clause is emitted, so a model
/// whose clause form is too large fails before its clauses fill memory.
pub(super) fn lower_within(
    exprs: &[ConditionExpr],
    clause_count: usize,
    constraint_count: usize,
    index: &BTreeMap<String, u32>,
    limit_bytes: u64,
) -> Result<ClauseModel> {
    let rostered_end = match clause_count.checked_add(constraint_count) {
        Some(end) if end <= exprs.len() => end,
        _ => bail!("condition block counts exceed the expression list"),
    };
    let Ok(symbol_count) = u32::try_from(index.len()) else {
        bail!("symbol count exceeds the variable range");
    };
    let mut lowering = Lowering {
        next_var: symbol_count,
        clauses: Vec::new(),
        section_bytes: 32 + 8 * exprs.len() as u64,
        limit_bytes,
    };
    lowering.check_size()?;
    let mut groups = Vec::with_capacity(exprs.len());
    for (i, expr) in exprs.iter().enumerate() {
        lowering.assert(expr, index)?;
        let roster_index = if i < clause_count || i >= rostered_end {
            None
        } else {
            Some(u32::try_from(i - clause_count)?)
        };
        groups.push(ClauseGroup {
            roster_index,
            clauses: std::mem::take(&mut lowering.clauses),
        });
    }
    Ok(ClauseModel {
        symbol_count,
        aux_count: lowering.next_var - symbol_count,
        groups,
    })
}

/// The value a node lowers to: a constant or a literal code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Value {
    True,
    False,
    Lit(u32),
}

impl Value {
    fn complement(self) -> Value {
        match self {
            Value::True => Value::False,
            Value::False => Value::True,
            Value::Lit(lit) => Value::Lit(negate(lit)),
        }
    }
}

fn negate(lit: u32) -> u32 {
    lit ^ 1
}

/// Lowering state: the next free variable, the clauses of the group being
/// lowered, and the serialized size of the clause section so far.
struct Lowering {
    next_var: u32,
    clauses: Vec<Vec<u32>>,
    section_bytes: u64,
    limit_bytes: u64,
}

impl Lowering {
    /// Assert `expr` into the current group (design section 3.3).
    fn assert(&mut self, expr: &ConditionExpr, index: &BTreeMap<String, u32>) -> Result<()> {
        match expr {
            ConditionExpr::And(left, right) => {
                self.assert(left, index)?;
                self.assert(right, index)
            }
            ConditionExpr::AllOf(children) => children
                .iter()
                .try_for_each(|child| self.assert(child, index)),
            _ => {
                match self.define(expr, index)? {
                    Value::True => Ok(()),
                    Value::False => self.emit(Vec::new()),
                    Value::Lit(lit) => self.emit(vec![lit]),
                }
            }
        }
    }

    /// The value of `expr`, emitting the defining clauses of every auxiliary
    /// it creates (design section 3.2).
    fn define(&mut self, expr: &ConditionExpr, index: &BTreeMap<String, u32>) -> Result<Value> {
        match expr {
            ConditionExpr::Bool(true) => Ok(Value::True),
            ConditionExpr::Bool(false) => Ok(Value::False),
            ConditionExpr::Predicate(predicate) => predicate_value(predicate, index),
            ConditionExpr::Not(inner) => Ok(self.define(inner, index)?.complement()),
            ConditionExpr::And(left, right) => {
                let values = self.define_all([left.as_ref(), right.as_ref()], index)?;
                self.conjunction(values)
            }
            ConditionExpr::AllOf(children) => {
                let values = self.define_all(children, index)?;
                self.conjunction(values)
            }
            ConditionExpr::Or(left, right) => {
                let values = self.define_all([left.as_ref(), right.as_ref()], index)?;
                self.disjunction(values)
            }
            ConditionExpr::AnyOf(children) => {
                let values = self.define_all(children, index)?;
                self.disjunction(values)
            }
            ConditionExpr::ExactlyOneOf(children) => {
                let values = self.define_all(children, index)?;
                self.exactly_one(values)
            }
            ConditionExpr::FacetCompare { .. } => {
                bail!("facet comparison reached clause lowering unexpanded")
            }
        }
    }

    fn define_all<'a>(
        &mut self,
        children: impl IntoIterator<Item = &'a ConditionExpr>,
        index: &BTreeMap<String, u32>,
    ) -> Result<Vec<Value>> {
        children
            .into_iter()
            .map(|child| self.define(child, index))
            .collect()
    }

    /// Conjunction over already defined children, in order.
    fn conjunction(&mut self, values: Vec<Value>) -> Result<Value> {
        let Some(lits) = reduce(values, Value::False, Value::True) else {
            return Ok(Value::False);
        };
        match lits.as_slice() {
            [] => Ok(Value::True),
            [lit] => Ok(Value::Lit(*lit)),
            _ => {
                let t = self.fresh()?;
                for &c in &lits {
                    self.emit(vec![negate(t), c])?;
                }
                let mut last = vec![t];
                last.extend(lits.iter().map(|&c| negate(c)));
                self.emit(last)?;
                Ok(Value::Lit(t))
            }
        }
    }

    /// Disjunction over already defined children, in order: the dual of
    /// [`Self::conjunction`].
    fn disjunction(&mut self, values: Vec<Value>) -> Result<Value> {
        let Some(lits) = reduce(values, Value::True, Value::False) else {
            return Ok(Value::True);
        };
        match lits.as_slice() {
            [] => Ok(Value::False),
            [lit] => Ok(Value::Lit(*lit)),
            _ => {
                let t = self.fresh()?;
                for &c in &lits {
                    self.emit(vec![t, negate(c)])?;
                }
                let mut last = vec![negate(t)];
                last.extend(lits.iter().copied());
                self.emit(last)?;
                Ok(Value::Lit(t))
            }
        }
    }

    /// Exactly-one over already defined children, in order. Repeated literals
    /// are kept: a literal listed twice can never be the only true child.
    fn exactly_one(&mut self, values: Vec<Value>) -> Result<Value> {
        let true_count = values.iter().filter(|v| **v == Value::True).count();
        let lits: Vec<u32> = values
            .iter()
            .filter_map(|v| match v {
                Value::Lit(lit) => Some(*lit),
                Value::True | Value::False => None,
            })
            .collect();
        if true_count >= 2 {
            return Ok(Value::False);
        }
        if true_count == 1 {
            let complements = lits.iter().map(|&l| Value::Lit(negate(l))).collect();
            return self.conjunction(complements);
        }
        match lits.as_slice() {
            [] => Ok(Value::False),
            [lit] => Ok(Value::Lit(*lit)),
            _ => {
                let t = self.fresh()?;
                let mut at_least_one = vec![negate(t)];
                at_least_one.extend(lits.iter().copied());
                self.emit(at_least_one)?;
                for i in 0..lits.len() {
                    for j in (i + 1)..lits.len() {
                        self.emit(vec![negate(t), negate(lits[i]), negate(lits[j])])?;
                    }
                }
                for i in 0..lits.len() {
                    let mut only_i = vec![t, negate(lits[i])];
                    only_i.extend(
                        lits.iter()
                            .enumerate()
                            .filter(|(j, _)| *j != i)
                            .map(|(_, &l)| l),
                    );
                    self.emit(only_i)?;
                }
                Ok(Value::Lit(t))
            }
        }
    }

    /// A new auxiliary variable; returns its positive literal.
    fn fresh(&mut self) -> Result<u32> {
        let var = self.next_var;
        if var >= 1 << 31 {
            bail!("auxiliary variables exceed the literal range");
        }
        self.next_var = var + 1;
        Ok(var << 1)
    }

    /// Append `clause` in normal form (design section 3.4): literals sorted
    /// ascending and deduplicated; a clause holding both polarities of one
    /// variable is dropped.
    fn emit(&mut self, mut clause: Vec<u32>) -> Result<()> {
        clause.sort_unstable();
        clause.dedup();
        if clause.windows(2).any(|pair| pair[1] == negate(pair[0])) {
            return Ok(());
        }
        self.section_bytes += 4 + 4 * clause.len() as u64;
        self.check_size()?;
        self.clauses.push(clause);
        Ok(())
    }

    /// Refuse a clause section larger than the limit.
    fn check_size(&self) -> Result<()> {
        if self.section_bytes > self.limit_bytes {
            bail!(
                "the clause form of the model exceeds {} bytes; the model is too large \
                 to compile",
                self.limit_bytes
            );
        }
        Ok(())
    }
}

/// The shared reduction of conjunction and disjunction: drop `identity`
/// children; `absorbing` or a complementary pair is `None` (the caller's
/// absorbing value); otherwise the distinct literals, first occurrence kept.
fn reduce(values: Vec<Value>, absorbing: Value, identity: Value) -> Option<Vec<u32>> {
    let mut lits: Vec<u32> = Vec::with_capacity(values.len());
    for value in values {
        match value {
            Value::Lit(lit) => lits.push(lit),
            constant if constant == absorbing => return None,
            constant => debug_assert_eq!(constant, identity),
        }
    }
    let present: BTreeSet<u32> = lits.iter().copied().collect();
    if present.iter().any(|&l| present.contains(&negate(l))) {
        return None;
    }
    let mut seen = BTreeSet::new();
    lits.retain(|&lit| seen.insert(lit));
    Some(lits)
}

/// The literal of a predicate: its symbol's positive literal for `==`, the
/// complement for `!=`.
fn predicate_value(predicate: &ConditionPredicate, index: &BTreeMap<String, u32>) -> Result<Value> {
    let name = symbol_name(&predicate.tag, &predicate.value);
    let Some(&var) = index.get(&name) else {
        bail!("missing symbol index for {name}");
    };
    if var >= 1 << 31 {
        bail!("symbol variable {var} exceeds the literal range");
    }
    let lit = var << 1;
    Ok(match predicate.op {
        ConditionPredicateOp::Eq => Value::Lit(lit),
        ConditionPredicateOp::NotEq => Value::Lit(negate(lit)),
    })
}
