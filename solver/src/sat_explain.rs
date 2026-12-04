// SPDX-License-Identifier: BUSL-1.1
//
// `SatSession::explain_rejection` — the labeled core of a rejection, served
// from the clause section (ADR-0077 D7; docs/design/sat-floor-engine.md
// section 8).
//
// The candidate is solved under every selector and every selection. A
// satisfiable solve is not a rejection. Otherwise the assumed selectors and
// selections the backend names in its final conflict are the start set, and
// one pass of plain deletion over it — selections newest first, then groups
// ascending — drops every element whose removal leaves the candidate still
// refuted. The backend core of a probe is never used to drop more, so the
// result depends on the session state and the candidate alone. An unknown
// solve anywhere is `Error::SolverBudgetExhausted`, never a partial core.
//
// The core is returned in the shape `Session::explain_rejection` returns: a
// selection is the atom it pins, a group is the set of symbols its clauses
// mention, carrying its roster position. A group forbids no single partial
// assignment, so its `forbidden` is empty and attribution names it by
// `roster_index` (compiler `unsat_attribution`).

use crate::backend::BackendError;
use crate::sat_backend::{SatBackend, SatLit, SatOutcome};
use crate::sat_session::{sat_fault, SatSession};
use crate::session::{
    CoreConstraintKind, Error, LabeledAtom, LabeledConstraint, LabeledCore, LabeledLiteral,
    RejectionExplanation,
};

/// One element of the start set: an applied selection or a clause group,
/// each by its position in the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    Selection(usize),
    Group(usize),
}

impl SatSession {
    /// Explain why applying `option` to `facet` would be rejected. Pure
    /// query: the selections are unchanged.
    ///
    /// - A pair whose `{facet}.{option}` symbol is not in the symbol table
    ///   is `Error::UnknownOption`, as on `SatSession::apply`.
    /// - An accepted option is `would_reject: false` with no core.
    /// - A rejected option is `would_reject: true` with a minimal core:
    ///   without any one of its elements the option is accepted.
    /// - A solve that reaches the learnt-clause budget is
    ///   `Error::SolverBudgetExhausted`.
    pub fn explain_rejection(
        &self,
        facet: &str,
        option: &str,
    ) -> Result<RejectionExplanation, Error> {
        let compound = format!("{facet}.{option}");
        let Some(index) = self.symbols.iter().position(|name| *name == compound) else {
            return Err(Error::UnknownOption {
                facet: facet.to_string(),
                value: option.to_string(),
            });
        };
        let candidate = SatLit::positive(self.symbol_vars[index]);

        let everything: Vec<Element> = (0..self.selections.len())
            .rev()
            .map(Element::Selection)
            .chain((0..self.selectors.len()).map(Element::Group))
            .collect();
        if self.solve_with(candidate, &everything)? {
            return Ok(RejectionExplanation {
                would_reject: false,
                core: None,
            });
        }

        let mut set: Vec<Element> = Vec::with_capacity(everything.len());
        {
            let backend = self.backend.borrow();
            for &element in &everything {
                if backend.core_contains(self.literal_of(element)).map_err(sat_fault)? {
                    set.push(element);
                }
            }
        }

        // One pass of plain deletion over the fixed order.
        let mut position = 0;
        while position < set.len() {
            let mut without = set.clone();
            without.remove(position);
            if self.solve_with(candidate, &without)? {
                position += 1;
            } else {
                set = without;
            }
        }

        Ok(RejectionExplanation {
            would_reject: true,
            core: Some(self.label(&compound, &set)?),
        })
    }

    /// The assumption literal of a start-set element.
    fn literal_of(&self, element: Element) -> SatLit {
        match element {
            Element::Selection(i) => self.selections[i].2,
            Element::Group(g) => self.selectors[g],
        }
    }

    /// Solve under `elements` and the candidate alone: `true` when
    /// satisfiable, `false` when not, the budget error when unknown.
    fn solve_with(&self, candidate: SatLit, elements: &[Element]) -> Result<bool, Error> {
        let mut assumptions: Vec<SatLit> = elements.iter().map(|&e| self.literal_of(e)).collect();
        assumptions.push(candidate);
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

    /// The labeled core of the minimal set, ordered as the diagram path
    /// orders it.
    fn label(&self, compound: &str, set: &[Element]) -> Result<LabeledCore, Error> {
        let mut constraints: Vec<LabeledConstraint> = Vec::with_capacity(set.len());
        for &element in set {
            constraints.push(match element {
                Element::Selection(i) => {
                    let (facet, value, _) = &self.selections[i];
                    let atom = LabeledAtom {
                        facet: facet.clone(),
                        value: value.clone(),
                    };
                    // As the diagram path labels the unit clause `(x)` of a
                    // pinned selection: the forbidden assignment rules x out.
                    LabeledConstraint {
                        kind: CoreConstraintKind::Selection,
                        atoms: vec![atom.clone()],
                        forbidden: vec![LabeledLiteral {
                            atom,
                            asserted: false,
                        }],
                        roster_index: None,
                    }
                }
                Element::Group(g) => {
                    let group = &self.groups[g];
                    let atoms = group
                        .symbols
                        .iter()
                        .map(|&s| atom_from_symbol(&self.symbols[s]))
                        .collect::<Result<Vec<_>, _>>()?;
                    LabeledConstraint {
                        kind: CoreConstraintKind::ModelRule,
                        atoms,
                        forbidden: Vec::new(),
                        roster_index: group.roster_index,
                    }
                }
            });
        }
        sort_like_the_diagram_path(&mut constraints);
        Ok(LabeledCore {
            rejected: atom_from_symbol(compound)?,
            conflicting_constraints: constraints,
            minimal: true,
        })
    }
}

/// The order `label_indexed_core` gives a core: selections before model
/// rules, then by atoms, then by forbidden assignment. The sort is stable,
/// so constraints equal on that key keep the deletion order.
fn sort_like_the_diagram_path(constraints: &mut Vec<LabeledConstraint>) {
    let rank = |kind: CoreConstraintKind| match kind {
        CoreConstraintKind::Selection => 0u8,
        CoreConstraintKind::ModelRule => 1u8,
    };
    constraints.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.atoms.cmp(&b.atoms))
            .then_with(|| a.forbidden.cmp(&b.forbidden))
    });
    constraints.dedup();
}

/// Split a `{facet}.{value}` symbol at its last `.`, as the diagram path
/// does; a symbol without one is a malformed symbol table.
fn atom_from_symbol(symbol: &str) -> Result<LabeledAtom, Error> {
    let (facet, value) = symbol.rsplit_once('.').ok_or(Error::Backend(
        BackendError::Invariant("sat explain: symbol is not in {facet}.{value} form"),
    ))?;
    Ok(LabeledAtom {
        facet: facet.to_string(),
        value: value.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ccm::Ccm;

    #[test]
    fn the_empty_stub_has_no_option_to_explain() {
        let s = SatSession::new(Ccm::default()).expect("the stub loads");
        assert_eq!(
            s.explain_rejection("any", "value"),
            Err(Error::UnknownOption {
                facet: "any".to_string(),
                value: "value".to_string(),
            })
        );
    }

    #[test]
    fn a_symbol_splits_at_its_last_dot() {
        let atom = atom_from_symbol("a.b.c").expect("a dotted symbol splits");
        assert_eq!((atom.facet.as_str(), atom.value.as_str()), ("a.b", "c"));
        assert!(atom_from_symbol("plain").is_err());
    }
}
