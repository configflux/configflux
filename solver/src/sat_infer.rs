// SPDX-License-Identifier: BUSL-1.1
//
// `SatSession::infer_forced` — the bindings the constraints force, found on
// the clause section in the rounds of the diagram-side inference of
// `session_compose` (ADR-0077 D6; docs/design/sat-floor-engine.md section 9).
//
// A round visits the facets in the given order and skips one that has a
// selection. A facet with no valid option ends inference with no bindings; a
// facet with exactly one is bound and pushed as a selection; rounds repeat
// until one binds nothing. Two bitsets over the symbols spare most solves:
// `witnessed` holds the symbols true in some model under the current
// selections, `refuted` the symbols no model has. `refuted` stays valid as
// selections are pushed, because assumptions only grow; `witnessed` is
// cleared by a push that narrows the solution set. Both are local to a call,
// and the selections a call pushes are gone again when it returns.

use crate::sat_backend::{SatBackend, SatLit};
use crate::sat_session::SatSession;
use crate::session::Error;

/// A binding: facet and value.
type Binding = (String, String);

impl SatSession {
    /// The bindings the constraints force on `facets`, in the order they are
    /// found. A facet with no valid option is a dead end: `Ok` with no
    /// bindings. A facet `facets` names that has no symbol is
    /// `Error::UnknownFacet`, before any solve; a solve that reaches the
    /// budget is `Error::SolverBudgetExhausted`. The selections are the same
    /// after the call as before it, on every path.
    pub fn infer_forced(&mut self, facets: &[String]) -> Result<Vec<Binding>, Error> {
        self.infer_forced_where(facets, |_, _| true)
    }

    /// `infer_forced`, binding a facet's only valid option only when
    /// `accept(facet, value)` holds. A refused option is neither bound nor
    /// pushed, and its facet is visited again in the next round.
    pub fn infer_forced_where(
        &mut self,
        facets: &[String],
        accept: impl Fn(&str, &str) -> bool,
    ) -> Result<Vec<Binding>, Error> {
        let members = facets
            .iter()
            .map(|facet| self.members(facet))
            .collect::<Result<Vec<_>, _>>()?;
        let depth = self.selections.len();
        let inferred = self.rounds(facets, &members, &accept);
        self.selections.truncate(depth);
        inferred
    }

    /// The rounds of inference. Leaves its pushes on the stack.
    fn rounds(
        &mut self,
        facets: &[String],
        members: &[Vec<usize>],
        accept: &impl Fn(&str, &str) -> bool,
    ) -> Result<Vec<Binding>, Error> {
        let mut witnessed = vec![false; self.symbols.len()];
        let mut refuted = vec![false; self.symbols.len()];
        let mut bindings: Vec<Binding> = Vec::new();
        loop {
            let mut changed = false;
            for (facet, symbols) in facets.iter().zip(members) {
                if self.selections.iter().any(|(selected, _, _)| selected == facet) {
                    continue;
                }
                let mut valid = Vec::new();
                for &symbol in symbols {
                    if witnessed[symbol] {
                        valid.push(symbol);
                    } else if !refuted[symbol] {
                        if self.solve(SatLit::positive(self.symbol_vars[symbol]))? {
                            self.witness(&mut witnessed);
                            valid.push(symbol);
                        } else {
                            refuted[symbol] = true;
                        }
                    }
                }
                let only = match valid.as_slice() {
                    [] => return Ok(Vec::new()),
                    [only] => *only,
                    _ => continue,
                };
                let value = self.symbols[only][facet.len() + 1..].to_string();
                if !accept(facet, &value) {
                    continue;
                }
                // Entailed already when no model avoids it: every earlier
                // model then satisfies the push, and `witnessed` holds.
                let var = self.symbol_vars[only];
                if self.solve(SatLit::negative(var))? {
                    witnessed.fill(false);
                }
                self.selections.push((facet.clone(), value.clone(), SatLit::positive(var)));
                bindings.push((facet.clone(), value));
                changed = true;
            }
            if !changed {
                return Ok(bindings);
            }
        }
    }

    /// The indices of `facet`'s symbols, in symbol-table order;
    /// `Error::UnknownFacet` when it has none.
    fn members(&self, facet: &str) -> Result<Vec<usize>, Error> {
        let prefix = format!("{facet}.");
        let members: Vec<usize> = self
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, name)| name.starts_with(&prefix))
            .map(|(index, _)| index)
            .collect();
        if members.is_empty() {
            return Err(Error::UnknownFacet(facet.to_string()));
        }
        Ok(members)
    }

    /// Mark every symbol true in the model of the last satisfiable solve.
    fn witness(&self, witnessed: &mut [bool]) {
        let backend = self.backend.borrow();
        for (seen, &var) in witnessed.iter_mut().zip(&self.symbol_vars) {
            *seen |= backend.model_value(var) == Some(true);
        }
    }
}
