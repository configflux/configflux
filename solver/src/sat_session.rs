// SPDX-License-Identifier: BUSL-1.1
//
// `solver::SatSession` — a configuration session served from the clause
// section of an artifact (ADR-0077 D5, D6; docs/design/sat-floor-engine.md
// sections 2 and 7).
//
// One incremental `BatsatBackend` lives as long as the session. Loading
// creates the symbol variables, the auxiliaries and one selector per clause
// group, and adds every clause of group `g` with the extra literal
// "not selector g". Nothing is added after that: every solve assumes all
// selectors, then the selections in application order, then the literal the
// call probes. The result shapes, option order and error cases are those of
// `Session`; a solve that reaches the learnt-clause budget is
// `Error::SolverBudgetExhausted` and changes nothing.
//
// The session reads neither the artifact's diagram nor its `serving_engine`:
// it serves any loaded artifact. It reaches the SAT library only through
// `SatBackend` and `BatsatBackend`'s inherent budget setter.

use core::cell::RefCell;

use crate::backend::BackendError;
use crate::ccm::Ccm;
use crate::ccm_clauses::ClauseGroup;
use crate::sat_backend::{SatBackend, SatError, SatLit, SatOutcome, SatVar};
use crate::session::{Error, ValidOptions};
use crate::BatsatBackend;

/// One applied selection: facet, value and the positive literal of its
/// symbol.
pub(crate) type Selection = (String, String, SatLit);

/// What an explanation needs of one clause group: its roster position and
/// the symbols (variables below `symbol_count`) its clauses mention,
/// ascending and without repeats.
#[derive(Debug)]
pub(crate) struct GroupSummary {
    pub(crate) roster_index: Option<u32>,
    pub(crate) symbols: Vec<usize>,
}

/// Configuration session over an artifact's clause section. Mirrors
/// `Session` method for method: `valid_options`, `apply` and `retract`
/// take and return the same types.
#[derive(Debug)]
pub struct SatSession {
    /// The one solver of the session. A `RefCell` because `valid_options`
    /// takes `&self`, as on `Session`, and a solve needs `&mut`.
    pub(crate) backend: RefCell<BatsatBackend>,
    /// The top-level symbol names, in symbol-table order.
    pub(crate) symbols: Vec<String>,
    /// The variable of symbol `i`, at position `i`.
    pub(crate) symbol_vars: Vec<SatVar>,
    /// The positive selector literal of each group, in group order.
    pub(crate) selectors: Vec<SatLit>,
    /// Roster position and symbols of each group, in group order.
    pub(crate) groups: Vec<GroupSummary>,
    /// Applied selections, oldest first.
    pub(crate) selections: Vec<Selection>,
    /// The empty stub `Ccm` (no artifact on disk): every call succeeds
    /// with an empty answer, as on `Session`.
    stub: bool,
}

impl SatSession {
    /// Load `ccm`'s clause section into a fresh solver whose solves may
    /// each produce the backend's default number of learnt clauses
    /// (`SAT_LEARNT_CLAUSE_BUDGET`).
    pub fn new(ccm: Ccm) -> Result<Self, Error> {
        Self::load(&ccm, None)
    }

    /// Load `ccm`'s clause section into a fresh solver whose solves may
    /// each produce `budget` learnt clauses before reporting
    /// `Error::SolverBudgetExhausted`.
    pub fn with_learnt_budget(ccm: Ccm, budget: u64) -> Result<Self, Error> {
        Self::load(&ccm, Some(budget))
    }

    fn load(ccm: &Ccm, budget: Option<u64>) -> Result<Self, Error> {
        let section = ccm.clause_section();
        let symbol_count = section.symbol_count as usize;
        let declared = symbol_count + section.aux_count as usize;
        let symbols: Vec<String> = ccm.top_symbols().variable_order().map(String::from).collect();
        if symbols.len() != symbol_count {
            return Err(fault("clause section and top-level symbol table disagree"));
        }

        let mut backend = BatsatBackend::new_solver();
        if let Some(budget) = budget {
            backend.set_learnt_budget(budget);
        }
        let vars: Vec<SatVar> = (0..declared + section.groups.len())
            .map(|_| backend.new_var())
            .collect();
        let selectors: Vec<SatLit> = vars[declared..].iter().map(|&v| SatLit::positive(v)).collect();
        for (group, selector) in section.groups.iter().zip(&selectors) {
            for clause in &group.clauses {
                let mut literals = Vec::with_capacity(clause.len() + 1);
                for &code in clause {
                    literals.push(literal(&vars[..declared], code)?);
                }
                literals.push(SatLit::negative(selector.var()));
                backend.add_clause(&literals).map_err(sat_fault)?;
            }
        }

        Ok(Self {
            backend: RefCell::new(backend),
            symbols,
            symbol_vars: vars[..symbol_count].to_vec(),
            selectors,
            groups: section.groups.iter().map(|g| summarize(g, symbol_count)).collect(),
            selections: Vec::new(),
            stub: ccm.symbols().is_none() && ccm.multi_part().is_none(),
        })
    }

    /// Options of `facet` still valid under the applied selections, in
    /// symbol-table order. A symbol true in the model of a satisfiable
    /// probe is valid without a solve of its own. A facet with no symbol
    /// is `Error::UnknownFacet`; any solve that reaches the budget is
    /// `Error::SolverBudgetExhausted`, with no partial answer.
    pub fn valid_options(&self, facet: &str) -> Result<ValidOptions, Error> {
        if self.stub {
            return Ok(ValidOptions::default());
        }
        let prefix = format!("{facet}.");
        let members: Vec<(SatVar, &str)> = self
            .symbols
            .iter()
            .zip(&self.symbol_vars)
            .filter_map(|(name, &var)| name.strip_prefix(&prefix).map(|value| (var, value)))
            .collect();
        if members.is_empty() {
            return Err(Error::UnknownFacet(facet.to_string()));
        }
        let mut valid = vec![false; members.len()];
        for (probe, &(var, _)) in members.iter().enumerate() {
            if valid[probe] || !self.solve(SatLit::positive(var))? {
                continue;
            }
            let backend = self.backend.borrow();
            for (seen, &(other, _)) in valid.iter_mut().zip(&members) {
                *seen |= backend.model_value(other) == Some(true);
            }
            valid[probe] = true;
        }
        let options: Vec<String> = members
            .iter()
            .zip(&valid)
            .filter(|(_, ok)| **ok)
            .map(|((_, value), _)| value.to_string())
            .collect();
        Ok(ValidOptions {
            count: options.len(),
            options,
        })
    }

    /// Apply `value` to `facet`. A pair whose `{facet}.{value}` symbol is
    /// not in the symbol table is `Error::UnknownOption`; an unsatisfiable
    /// solve is `Error::Conflict`; a solve that reaches the budget is
    /// `Error::SolverBudgetExhausted`. Only a satisfiable solve pushes.
    pub fn apply(&mut self, facet: &str, value: &str) -> Result<(), Error> {
        if self.stub {
            return Ok(());
        }
        let compound = format!("{facet}.{value}");
        let Some(index) = self.symbols.iter().position(|name| *name == compound) else {
            return Err(Error::UnknownOption {
                facet: facet.to_string(),
                value: value.to_string(),
            });
        };
        let symbol = SatLit::positive(self.symbol_vars[index]);
        if !self.solve(symbol)? {
            return Err(Error::Conflict {
                facet: facet.to_string(),
                value: value.to_string(),
            });
        }
        self.selections.push((facet.to_string(), value.to_string(), symbol));
        Ok(())
    }

    /// Retract the newest selection, last in first out. The `facet`
    /// argument is accepted and not consulted, as on `Session::retract`
    /// (ADR-0003 §4); an empty stack is a successful no-op.
    pub fn retract(&mut self, _facet: &str) -> Result<(), Error> {
        self.selections.pop();
        Ok(())
    }

    /// Solve under every selector, the selections and `probe`: `true` when
    /// satisfiable, `false` when not, the budget error when unknown.
    pub(crate) fn solve(&self, probe: SatLit) -> Result<bool, Error> {
        let mut assumptions = self.selectors.clone();
        assumptions.extend(self.selections.iter().map(|(_, _, symbol)| *symbol));
        assumptions.push(probe);
        let outcome = self
            .backend
            .borrow_mut()
            .solve_with_assumptions(&assumptions)
            .map_err(sat_fault)?;
        match outcome {
            SatOutcome::Sat => Ok(true),
            SatOutcome::Unsat => Ok(false),
            SatOutcome::Unknown => Err(Error::SolverBudgetExhausted),
        }
    }
}

/// The roster position of `group` and the symbols its clauses mention.
fn summarize(group: &ClauseGroup, symbol_count: usize) -> GroupSummary {
    let mut symbols: Vec<usize> = group
        .clauses
        .iter()
        .flatten()
        .map(|&code| (code >> 1) as usize)
        .filter(|&var| var < symbol_count)
        .collect();
    symbols.sort_unstable();
    symbols.dedup();
    GroupSummary {
        roster_index: group.roster_index,
        symbols,
    }
}

/// The literal of clause-section code `code`: variable `code >> 1`, negated
/// when the low bit is set (design section 2).
fn literal(vars: &[SatVar], code: u32) -> Result<SatLit, Error> {
    let var = *vars
        .get((code >> 1) as usize)
        .ok_or_else(|| fault("clause literal names an undeclared variable"))?;
    Ok(if code & 1 == 1 {
        SatLit::negative(var)
    } else {
        SatLit::positive(var)
    })
}

/// A SAT-side fault, carried as a backend invariant like `explain.rs` does.
fn fault(msg: &'static str) -> Error {
    Error::Backend(BackendError::Invariant(msg))
}

pub(crate) fn sat_fault(err: SatError) -> Error {
    fault(match err {
        SatError::TopLevelUnsat => "sat session: clause set unsatisfiable at load",
        SatError::NoCoreAvailable => "sat session: no unsat core",
        SatError::Invariant(msg) => msg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_stub_answers_like_the_diagram_session() {
        let mut s = SatSession::new(Ccm::default()).expect("the stub loads");
        assert_eq!(s.valid_options("any"), Ok(ValidOptions::default()));
        assert_eq!(s.apply("any", "value"), Ok(()));
        assert_eq!(s.retract("any"), Ok(()));
        assert_eq!(s.retract("any"), Ok(()));
    }

    #[test]
    fn budget_error_display_is_stable() {
        assert_eq!(
            Error::SolverBudgetExhausted.to_string(),
            "solver budget exhausted before a verdict"
        );
    }

    #[test]
    fn literal_codes_map_to_variable_and_polarity() {
        let vars = [SatVar(0), SatVar(1)];
        assert_eq!(literal(&vars, 2), Ok(SatLit::positive(SatVar(1))));
        assert_eq!(literal(&vars, 3), Ok(SatLit::negative(SatVar(1))));
        assert!(literal(&vars, 4).is_err(), "variable 2 is not declared");
    }
}
