// SPDX-License-Identifier: BUSL-1.1

//! `apply` delegates a delta with an EMPTY facet OR an EMPTY
//! option to the compiler, each on its own.
//!
//! The pre-screen is one disjunction, and the two emptiness checks are separate
//! arms of it. An arm that required both to be empty at once would let a delta
//! with exactly one blank half through to the solver path. Where the solver
//! model is reachable that path hands the request back to the compiler anyway,
//! so the difference only shows where the model is NOT reachable: the solver
//! path fails closed with its own code, while the compiler's refusal of the
//! malformed delta is the answer the caller can act on. The handle here has no
//! `.ccm`, which is what separates the two.

use compiler::loader_api::apply_selection;
use compiler::product_api::OperationStatus;

use super::{apply_request, compile_fixture, selection, SITE_CONTAINER_FIXTURE};

/// One delta over a coherent state and a handle with no reachable `.ccm`,
/// asserted as an error carrying the compiler's whole envelope.
fn assert_delegated_to_the_compiler(facet: &str, option: &str) {
    let compiled = compile_fixture("empty-delta", SITE_CONTAINER_FIXTURE);
    let state = selection(&compiled.handle, &[("site", "factory_b")], &[]);
    let mut handle = compiled.handle.clone();
    handle.ccm_ref = String::new();

    let request = apply_request(&handle, &state, facet, option);
    let expected = apply_selection(request.clone());
    let applied = crate::apply(request);

    assert_eq!(
        expected.status,
        OperationStatus::Error,
        "premise: the compiler refuses delta {facet:?}={option:?}"
    );
    assert_eq!(
        applied, expected,
        "delta {facet:?}={option:?} must come back as the compiler's whole envelope"
    );
}

#[test]
fn a_delta_with_an_empty_option_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler("container", "");
}

#[test]
fn a_delta_with_a_blank_option_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler("container", "   ");
}

#[test]
fn a_delta_with_an_empty_facet_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler("", "c2");
}

#[test]
fn a_delta_with_a_blank_facet_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler("   ", "c2");
}
