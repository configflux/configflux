// SPDX-License-Identifier: BUSL-1.1

//! `infer_forced_bindings` ABORTS on a facet with zero valid
//! options rather than skipping it and carrying on with the rest of the roster.
//!
//! On a satisfiable model with a closed roster the two policies agree (ADR-0054
//! §5.2: every closed facet keeps at least one option, so zero options anywhere
//! means the formula is already unsatisfiable and every facet returns zero). They
//! part company only where zero options does NOT imply unsat, which the function's
//! doc comment names as the reason the abort must stay. This pins that case.

use std::path::Path;

use compiler::loader_api::closed_facet_domains;
use solver::{CuddBackend, Session};

use super::{compile_fixture, request, selection};

/// The roster's source: `mode` is CLOSED here, and `only` is a one-value closed
/// domain the solver holds as the bare root assertion `only == 'v1'`.
const ROSTER_SOURCE_FIXTURE: &str = r#"{
    "package": "zero_option_roster",
    "version": "1.0.0",
    "facets": {
        "mode": { "values": ["m1", "m2"], "default": "m1" },
        "only": { "values": ["v1"] }
    },
    "components": {
        "svc": { "type": "service" }
    }
}"#;

/// The `.ccm` the session is built from: the same two facets, but `mode` is OPEN,
/// so the model gives it at-most-one and NO at-least-one, and both of its values
/// are forbidden. The formula stays satisfiable (`mode` is simply unset) while
/// `mode` holds zero valid options, and `only` is still forced to `v1`.
const ZERO_OPTION_CCM_FIXTURE: &str = r#"{
    "package": "zero_option_ccm",
    "version": "1.0.0",
    "facets": {
        "mode": { "values": ["m1", "m2"], "default": "m1", "open": true },
        "only": { "values": ["v1"] }
    },
    "constraints": {
        "m1_withdrawn": { "condition": "mode != 'm1'" },
        "m2_withdrawn": { "condition": "mode != 'm2'" }
    },
    "components": {
        "svc": { "type": "service" }
    }
}"#;

/// A facet with no valid option on a formula that is NOT unsatisfiable must
/// still make inference give up wholesale: skipping it would let `only` be
/// recorded as implied from a model whose facet roster has just contradicted
/// the session's.
///
/// `mode` sorts before `only`, so the abort is also what discards nothing
/// recorded earlier and what stops the later facet from being reached.
#[test]
fn a_facet_with_no_valid_option_abandons_inference_for_the_whole_roster() {
    let roster = compile_fixture("zero-option-roster", ROSTER_SOURCE_FIXTURE);
    let zero = compile_fixture("zero-option-ccm", ZERO_OPTION_CCM_FIXTURE);

    let closed = closed_facet_domains(&roster.handle).expect("closed roster over the source");
    let state = selection(&roster.handle, &[], &[]);
    let load = || {
        Session::<CuddBackend>::load_ccm(Path::new(zero.handle.ccm_ref.trim()))
            .expect("zero-option .ccm loads")
    };

    // Premise: the session over this `.ccm` really is satisfiable, holds no
    // option for `mode`, and does force `only`. Without it the assertion below
    // could pass for an unrelated reason.
    let probe = Session::<CuddBackend>::new(load()).expect("session over the zero-option .ccm");
    assert!(
        probe.valid_options("mode").expect("mode is modelled").options.is_empty(),
        "premise: `mode` has no valid option"
    );
    assert_eq!(
        probe.valid_options("only").expect("only is modelled").options,
        vec!["v1".to_string()],
        "premise: the formula is satisfiable and forces `only`"
    );

    let implied = crate::infer_forced_bindings(load(), &closed, &request(&roster.handle, &state));

    assert!(
        implied.is_empty(),
        "a zero-option facet must abort inference, not be skipped: {implied:?}"
    );
}
