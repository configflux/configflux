// SPDX-License-Identifier: BUSL-1.1

//! The engine a model's artifact names (ADR-0077 D6), behind one type.
//!
//! The composition code asks `Engine` for valid options, apply and
//! explanation and does not know which engine answers. Forced-binding
//! inference is the exception: the diagram's rounds run in the composition
//! code, the SAT engine's in one solver pass behind `infer_forced`. `open` reads the
//! engine the artifact names: a decision diagram session for a single
//! partition without a bridge, the SAT session for everything else. Each
//! method forwards to the method of the same meaning on the session of the
//! arm, so the answers keep the types of `solver::Session`.
//!
//! The enum is private to this crate. Nothing outside `session_compose`
//! names it.

use solver::{
    BackendError, Ccm, ConstraintRef, CuddBackend, Error, RejectionExplanation, SatSession,
    ServingEngine, Session, Symbols, ValidOptions,
};

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    /// When set, `open` chooses the SAT engine whatever the artifact names.
    static FORCE_SAT: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// When set, forced-binding inference on the SAT engine fails as if its
    /// search budget were exhausted.
    static FAIL_SAT_INFERENCE: Cell<bool> = const { Cell::new(false) };
}

/// Make `open` choose the SAT engine on this thread (`on`), or the engine
/// the artifact names (`!on`).
#[cfg(test)]
pub(crate) fn force_sat_engine(on: bool) {
    FORCE_SAT.with(|flag| flag.set(on));
}

/// Make forced-binding inference on the SAT engine fail on this thread
/// (`on`), or run (`!on`).
#[cfg(test)]
pub(crate) fn fail_sat_inference(on: bool) {
    FAIL_SAT_INFERENCE.with(|flag| flag.set(on));
}

/// A session over the engine the artifact names.
pub(crate) enum Engine {
    /// The decision diagram session.
    Bdd(Session<CuddBackend>),
    /// The SAT session. `SatSession` does not expose the top-level symbol
    /// table or the roster of the artifact, so the arm keeps what the
    /// composition code reads from the `Ccm` it was opened over.
    Sat {
        session: SatSession,
        symbols: Symbols,
        roster: Vec<ConstraintRef>,
    },
}

impl Engine {
    /// Open the engine `ccm` names.
    pub(crate) fn open(ccm: Ccm) -> Result<Self, Error> {
        #[cfg(test)]
        let forced = FORCE_SAT.with(Cell::get);
        #[cfg(not(test))]
        let forced = false;
        if forced || ccm.serving_engine() == ServingEngine::Sat {
            let symbols = ccm.top_symbols().clone();
            let roster = ccm.constraint_roster();
            let session = SatSession::new(ccm)?;
            return Ok(Self::Sat {
                session,
                symbols,
                roster,
            });
        }
        Ok(Self::Bdd(Session::<CuddBackend>::new(ccm)?))
    }

    /// Whether the model has a symbol table to ask. `false` for the empty
    /// stub, which carries no constraints.
    pub(crate) fn has_model(&self) -> bool {
        match self {
            Self::Bdd(session) => session.ccm().symbols().is_some(),
            Self::Sat { symbols, .. } => symbols.variable_order().next().is_some(),
        }
    }

    /// Whether the symbol table contains the facet `facet` (some
    /// `{facet}.{value}` symbol is present). Mirrors the prefix convention
    /// `valid_options` uses to recognise a facet.
    pub(crate) fn facet_present(&self, facet: &str) -> bool {
        let symbols = match self {
            Self::Bdd(session) => match session.ccm().symbols() {
                Some(symbols) => symbols,
                None => return false,
            },
            Self::Sat { symbols, .. } => symbols,
        };
        let prefix = format!("{facet}.");
        symbols.variable_order().any(|sym| sym.starts_with(&prefix))
    }

    /// Options of `facet` still valid under the applied selections.
    pub(crate) fn valid_options(&self, facet: &str) -> Result<ValidOptions, Error> {
        match self {
            Self::Bdd(session) => session.valid_options(facet),
            Self::Sat { session, .. } => session.valid_options(facet),
        }
    }

    /// Apply the selection `facet = value`.
    pub(crate) fn apply(&mut self, facet: &str, value: &str) -> Result<(), Error> {
        match self {
            Self::Bdd(session) => session.apply(facet, value),
            Self::Sat { session, .. } => session.apply(facet, value),
        }
    }

    /// Why `facet = option` would be rejected, as a labeled core.
    pub(crate) fn explain_rejection(
        &self,
        facet: &str,
        option: &str,
    ) -> Result<RejectionExplanation, Error> {
        match self {
            Self::Bdd(session) => session.explain_rejection(facet, option),
            Self::Sat { session, .. } => session.explain_rejection(facet, option),
        }
    }

    /// The bindings the constraints force on `facets`, binding a facet's
    /// only valid option only when `accept` holds, with the session's
    /// selections unchanged afterwards (`SatSession::infer_forced_where`).
    /// The SAT arm only: the composition code runs the diagram's rounds
    /// itself, so the diagram arm answers with an invariant error.
    pub(crate) fn infer_forced(
        &mut self,
        facets: &[String],
        accept: impl Fn(&str, &str) -> bool,
    ) -> Result<Vec<(String, String)>, Error> {
        match self {
            Self::Bdd(_) => Err(Error::Backend(BackendError::Invariant(
                "forced-binding inference on the diagram runs in the composition code",
            ))),
            Self::Sat { session, .. } => {
                #[cfg(test)]
                if FAIL_SAT_INFERENCE.with(Cell::get) {
                    return Err(Error::SolverBudgetExhausted);
                }
                session.infer_forced_where(facets, accept)
            }
        }
    }

    /// The declared-constraint roster the artifact carries.
    pub(crate) fn constraint_roster(&self) -> Vec<ConstraintRef> {
        match self {
            Self::Bdd(session) => session.ccm().constraint_roster(),
            Self::Sat { roster, .. } => roster.clone(),
        }
    }
}
