// SPDX-License-Identifier: BUSL-1.1

//! `options` delegates a request with a wrong schema version,
//! and a request with an empty facet, to the compiler, each on its own.
//!
//! The pre-screen is one disjunction whose first two arms are separate checks. An
//! arm that required the schema to be wrong AND the facet to be empty at once, or
//! that let an empty facet through unless the state was also incoherent, would
//! hand a request with exactly one defect to the solver path. Where the solver
//! model is reachable that path hands the request back to the compiler anyway, so
//! the difference only shows where the model is NOT reachable: the solver path
//! fails closed with its own code, while the compiler's refusal of the malformed
//! request is the answer the caller can act on. The handle here has no `.ccm`,
//! which is what separates the two.

use compiler::loader_api::{get_selection_options, E_SELECTION_SOLVER_MODEL_UNAVAILABLE};
use compiler::product_api::{OperationStatus, PRODUCT_SCHEMA_VERSION};

use super::{compile_fixture, options_code, options_request, selection, SITE_CONTAINER_FIXTURE};

/// One request over a coherent state and a handle with no reachable `.ccm`,
/// asserted as the compiler's whole refusal envelope.
fn assert_delegated_to_the_compiler(schema_version: u32, facet: &str) {
    let compiled = compile_fixture("options-prescreen", SITE_CONTAINER_FIXTURE);
    let state = selection(&compiled.handle, &[("site", "factory_b")], &[]);
    let mut handle = compiled.handle.clone();
    handle.ccm_ref = String::new();

    let mut request = options_request(&handle, &state, facet);
    request.schema_version = schema_version;
    let expected = get_selection_options(request.clone());
    let listed = crate::options(request);

    assert_eq!(
        expected.status,
        OperationStatus::Error,
        "premise: the compiler refuses schema {schema_version} facet {facet:?}"
    );
    assert_ne!(
        options_code(&expected),
        E_SELECTION_SOLVER_MODEL_UNAVAILABLE,
        "premise: the compiler's refusal is not the solver path's own code"
    );
    assert_eq!(
        listed, expected,
        "schema {schema_version} facet {facet:?} must come back as the compiler's whole envelope"
    );
}

#[test]
fn a_request_with_an_empty_facet_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler(PRODUCT_SCHEMA_VERSION, "");
}

#[test]
fn a_request_with_a_blank_facet_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler(PRODUCT_SCHEMA_VERSION, "   ");
}

#[test]
fn a_request_with_an_unsupported_schema_version_is_the_compilers_refusal() {
    assert_delegated_to_the_compiler(PRODUCT_SCHEMA_VERSION + 1, "container");
}
