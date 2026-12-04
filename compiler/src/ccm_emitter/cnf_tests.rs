// SPDX-License-Identifier: BUSL-1.1

//! Unit tests of the canonical clause lowering (`cnf.rs`). Expressions are
//! built by hand; the decision diagram built by `compile_expr` is the oracle
//! of the equivalence test.

use super::bdd::{eval, BddBuilder};
use super::cnf::*;
use super::compile_expr;
use super::ConditionExpr;
use crate::conditions::{ConditionPredicate, ConditionPredicateOp};
use std::collections::BTreeMap;

fn pred(tag: &str, op: ConditionPredicateOp, value: &str) -> ConditionExpr {
    ConditionExpr::Predicate(ConditionPredicate {
        tag: tag.to_string(),
        op,
        value: value.to_string(),
    })
}

fn eq(tag: &str, value: &str) -> ConditionExpr {
    pred(tag, ConditionPredicateOp::Eq, value)
}

fn not_eq(tag: &str, value: &str) -> ConditionExpr {
    pred(tag, ConditionPredicateOp::NotEq, value)
}

fn not(expr: ConditionExpr) -> ConditionExpr {
    ConditionExpr::Not(Box::new(expr))
}

fn and(left: ConditionExpr, right: ConditionExpr) -> ConditionExpr {
    ConditionExpr::And(Box::new(left), Box::new(right))
}

fn or(left: ConditionExpr, right: ConditionExpr) -> ConditionExpr {
    ConditionExpr::Or(Box::new(left), Box::new(right))
}

/// Symbol index over `names` sorted ascending: variables `0..n`.
fn index_of(names: &[&str]) -> BTreeMap<String, u32> {
    let mut sorted: Vec<&str> = names.to_vec();
    sorted.sort_unstable();
    sorted
        .iter()
        .enumerate()
        .map(|(i, name)| (name.to_string(), i as u32))
        .collect()
}

/// The `Eq` predicate of the only symbol `f.v` (variable 0).
fn p() -> ConditionExpr {
    eq("f", "v")
}

fn lower_single(expr: ConditionExpr, names: &[&str]) -> ClauseModel {
    lower_condition_model(&[expr], 1, 0, &index_of(names)).expect("lowering succeeds")
}

fn worked_example_a() -> (Vec<ConditionExpr>, BTreeMap<String, u32>) {
    let expr = ConditionExpr::ExactlyOneOf(vec![eq("color", "red"), eq("color", "blue")]);
    (vec![expr], index_of(&["color.red", "color.blue"]))
}

#[test]
fn worked_example_a_exactly_one_of_two() {
    let (exprs, index) = worked_example_a();
    let model = lower_condition_model(&exprs, 1, 0, &index).expect("lowering succeeds");
    assert_eq!(model.symbol_count, 2);
    assert_eq!(model.aux_count, 1);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].roster_index, None);
    assert_eq!(
        model.groups[0].clauses,
        vec![vec![0, 2, 5], vec![1, 3, 5], vec![0, 3, 4], vec![1, 2, 4], vec![4]]
    );
}

#[test]
fn worked_example_b_negated_conjunction() {
    let expr = not(and(eq("a", "x"), not(eq("b", "y"))));
    let index = index_of(&["a.x", "b.y"]);
    let model = lower_condition_model(&[expr], 0, 1, &index).expect("lowering succeeds");
    assert_eq!(model.symbol_count, 2);
    assert_eq!(model.aux_count, 1);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].roster_index, Some(0));
    assert_eq!(
        model.groups[0].clauses,
        vec![vec![0, 5], vec![3, 5], vec![1, 2, 4], vec![5]]
    );
}

#[test]
fn symbol_tautology_lowers_to_an_empty_group() {
    let model = lower_single(or(eq("f", "v"), not_eq("f", "v")), &["f.v"]);
    assert_eq!(model.aux_count, 0);
    assert_eq!(model.groups.len(), 1);
    assert!(model.groups[0].clauses.is_empty());
}

#[test]
fn contradiction_lowers_to_the_empty_clause() {
    let expr = or(and(p(), not(p())), ConditionExpr::Bool(false));
    let model = lower_single(expr, &["f.v"]);
    assert_eq!(model.aux_count, 0);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].clauses, vec![Vec::<u32>::new()]);
}

#[test]
fn double_negation_allocates_no_auxiliary() {
    let model = lower_single(not(not(p())), &["f.v"]);
    assert_eq!(model.aux_count, 0);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].clauses, vec![vec![0]]);
}

#[test]
fn a_conjunction_of_one_distinct_literal_is_that_literal() {
    for inner in [and(p(), ConditionExpr::Bool(true)), and(p(), p())] {
        let model = lower_single(not(inner), &["f.v"]);
        assert_eq!(model.aux_count, 0);
        assert_eq!(model.groups.len(), 1);
        assert_eq!(model.groups[0].clauses, vec![vec![1]]);
    }
}

#[test]
fn exactly_one_with_a_repeated_literal_is_false() {
    let model = lower_single(ConditionExpr::ExactlyOneOf(vec![p(), p()]), &["f.v"]);
    assert_eq!(model.aux_count, 1);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].clauses, vec![vec![0, 3], vec![1, 3], vec![2]]);
    for value in [true, false] {
        assert!(
            propagate(&model, &[value]).is_none(),
            "propagation from variable 0 = {value} must end in conflict"
        );
    }
}

#[test]
fn a_clause_form_over_the_size_limit_is_refused() {
    let (exprs, index) = worked_example_a();
    // Worked example A serializes to 112 bytes (design section 4).
    let model = lower_within(&exprs, 1, 0, &index, 112).expect("112 bytes fit a 112-byte limit");
    assert_eq!(model.groups[0].clauses.len(), 5);
    let err = lower_within(&exprs, 1, 0, &index, 111).expect_err("111 bytes are too few");
    assert!(err.to_string().contains("exceeds 111 bytes"), "{err}");
    let err = lower_within(&exprs, 1, 0, &index, 39).expect_err("header and group table are 40");
    assert!(err.to_string().contains("exceeds 39 bytes"), "{err}");
}

#[test]
fn missing_symbol_is_an_error() {
    let err = lower_condition_model(&[eq("f", "z")], 1, 0, &index_of(&["f.v"]))
        .expect_err("a symbol outside the index is refused");
    assert_eq!(err.to_string(), "missing symbol index for f.z");
}

#[test]
fn facet_compare_is_an_error() {
    let expr = ConditionExpr::FacetCompare {
        left: "f".to_string(),
        op: ConditionPredicateOp::Eq,
        right: "g".to_string(),
    };
    let err = lower_condition_model(&[expr], 1, 0, &index_of(&["f.v"]))
        .expect_err("an unexpanded facet comparison is refused");
    assert_eq!(
        err.to_string(),
        "facet comparison reached clause lowering unexpanded"
    );
}

#[test]
fn block_counts_beyond_the_list_are_an_error() {
    let err = lower_condition_model(&[p()], 1, 1, &index_of(&["f.v"]))
        .expect_err("block counts beyond the list are refused");
    assert_eq!(
        err.to_string(),
        "condition block counts exceed the expression list"
    );
}

#[test]
fn lowering_is_deterministic() {
    let (exprs, index) = worked_example_a();
    let first = lower_condition_model(&exprs, 1, 0, &index).expect("lowering succeeds");
    let second = lower_condition_model(&exprs, 1, 0, &index).expect("lowering succeeds");
    assert_eq!(first, second);
}

/// Unit propagation to fixpoint from the given symbol values (variables
/// `0..symbols.len()`). `None` is a conflict; otherwise the final partial
/// assignment over `symbol_count + aux_count` variables.
fn propagate(model: &ClauseModel, symbols: &[bool]) -> Option<Vec<Option<bool>>> {
    let total = (model.symbol_count + model.aux_count) as usize;
    let mut values: Vec<Option<bool>> = vec![None; total];
    for (var, value) in symbols.iter().enumerate() {
        values[var] = Some(*value);
    }
    let lit_value = |values: &[Option<bool>], lit: u32| {
        values[(lit >> 1) as usize].map(|v| v != (lit & 1 == 1))
    };
    loop {
        let mut changed = false;
        for clause in model.groups.iter().flat_map(|g| g.clauses.iter()) {
            let mut unassigned = Vec::new();
            let mut satisfied = false;
            for &lit in clause {
                match lit_value(&values, lit) {
                    Some(true) => {
                        satisfied = true;
                        break;
                    }
                    Some(false) => {}
                    None => unassigned.push(lit),
                }
            }
            if satisfied {
                continue;
            }
            match unassigned.as_slice() {
                [] => return None,
                [lit] => {
                    values[(lit >> 1) as usize] = Some(lit & 1 == 0);
                    changed = true;
                }
                _ => {}
            }
        }
        if !changed {
            return Some(values);
        }
    }
}

/// The fixed linear congruential generator of the equivalence test.
struct Lcg {
    state: u64,
}

impl Lcg {
    fn draw(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state >> 33
    }

    fn gen(&mut self, depth: u32, symbols: &[(&str, &str)]) -> ConditionExpr {
        if depth == 0 || self.draw() % 8 == 0 {
            let leaf = self.draw() % 10;
            return match leaf {
                0..=3 => {
                    let (tag, value) = symbols[leaf as usize];
                    eq(tag, value)
                }
                4..=7 => {
                    let (tag, value) = symbols[(leaf - 4) as usize];
                    not_eq(tag, value)
                }
                8 => ConditionExpr::Bool(true),
                _ => ConditionExpr::Bool(false),
            };
        }
        let kind = self.draw() % 6;
        match kind {
            0 => not(self.gen(depth - 1, symbols)),
            1 => and(self.gen(depth - 1, symbols), self.gen(depth - 1, symbols)),
            2 => or(self.gen(depth - 1, symbols), self.gen(depth - 1, symbols)),
            _ => {
                let count = self.draw() % 4;
                let children = (0..count).map(|_| self.gen(depth - 1, symbols)).collect();
                match kind {
                    3 => ConditionExpr::AnyOf(children),
                    4 => ConditionExpr::AllOf(children),
                    _ => ConditionExpr::ExactlyOneOf(children),
                }
            }
        }
    }
}

#[test]
fn req_ccm_004_clause_lowering_agrees_with_the_bdd_on_every_assignment() {
    let symbols = [("f", "a"), ("f", "b"), ("g", "a"), ("g", "b")];
    let index = index_of(&["f.a", "f.b", "g.a", "g.b"]);
    for seed in 1..=300u64 {
        let mut lcg = Lcg { state: seed };
        let exprs: Vec<ConditionExpr> = (0..3).map(|_| lcg.gen(4, &symbols)).collect();
        let model = lower_condition_model(&exprs, 1, 1, &index).expect("lowering succeeds");
        let again = lower_condition_model(&exprs, 1, 1, &index).expect("lowering succeeds");
        assert_eq!(model, again, "seed {seed}: lowering is not deterministic");
        let rosters: Vec<Option<u32>> = model.groups.iter().map(|g| g.roster_index).collect();
        assert_eq!(rosters, vec![None, Some(0), None], "seed {seed}");
        assert_eq!(model.symbol_count, 4, "seed {seed}");

        let mut builder = BddBuilder::default();
        let roots: Vec<u32> = exprs
            .iter()
            .map(|expr| compile_expr(&mut builder, expr, &index).expect("bdd compiles"))
            .collect();
        for mask in 0u32..16 {
            let bits: Vec<bool> = (0..4).map(|var| mask & (1 << var) != 0).collect();
            let assignment: BTreeMap<u32, bool> = bits
                .iter()
                .enumerate()
                .map(|(var, value)| (var as u32, *value))
                .collect();
            let bdd_true = roots
                .iter()
                .all(|&root| eval(&builder, root, &assignment));
            let outcome = propagate(&model, &bits);
            assert_eq!(
                outcome.is_none(),
                !bdd_true,
                "seed {seed}, assignment {bits:?}, exprs {exprs:?}"
            );
            if let Some(values) = outcome {
                assert!(
                    values.iter().all(Option::is_some),
                    "seed {seed}, assignment {bits:?}: a variable stayed unassigned"
                );
                for clause in model.groups.iter().flat_map(|g| g.clauses.iter()) {
                    let holds = clause.iter().any(|&lit| {
                        values[(lit >> 1) as usize] == Some(lit & 1 == 0)
                    });
                    assert!(holds, "seed {seed}, assignment {bits:?}: clause {clause:?} fails");
                }
            }
        }
    }
}
