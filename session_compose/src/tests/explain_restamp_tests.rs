// SPDX-License-Identifier: BUSL-1.1

//! `explain_as_successful_query` re-stamps EVERY envelope
//! field that reports the outcome, not just the ones a caller usually leaves at
//! their defaults.

use std::collections::BTreeMap;

use compiler::loader_api::{
    ExplainRejectionResult, RejectionReason, E_SELECTION_UNKNOWN_FACET,
};
use compiler::product_api::{
    Diagnostic, DiagnosticSeverity, DiagnosticsReport, OperationStatus, PRODUCT_SCHEMA_VERSION,
};

/// A compiler-rendered explain result that reads as a command ERROR on every
/// outcome field: error status, non-zero counts, a diagnostics reference, and a
/// non-empty diagnostics report. Every one of those must be overwritten, so none
/// may coincide with the successful-query value (`Ok`, `0`, `0`, `None`, empty).
fn explain_result_reporting_an_error() -> ExplainRejectionResult {
    let diagnostic = Diagnostic {
        code: E_SELECTION_UNKNOWN_FACET.to_string(),
        severity: DiagnosticSeverity::Error,
        message: "Unknown selection facet 'region'".to_string(),
        source_id: None,
        entity_path: None,
        hint: None,
    };
    ExplainRejectionResult {
        schema_version: PRODUCT_SCHEMA_VERSION,
        status: OperationStatus::Error,
        model_hash: "model-hash".to_string(),
        scope: "all".to_string(),
        facet: "region".to_string(),
        option: "us".to_string(),
        rejection: RejectionReason {
            code: E_SELECTION_UNKNOWN_FACET.to_string(),
            message: "Unknown selection facet 'region'".to_string(),
            blocking_choices: BTreeMap::from([("site".to_string(), "factory_b".to_string())]),
            hint: Some("a hint".to_string()),
            unsat_core: None,
        },
        error_count: 3,
        warning_count: 2,
        diagnostics_ref: Some("diagnostics.json".to_string()),
        diagnostics: DiagnosticsReport {
            schema_version: PRODUCT_SCHEMA_VERSION,
            diagnostics: vec![diagnostic],
            error_count: 3,
            warning_count: 2,
        },
    }
}

#[test]
fn a_rejection_restamped_as_a_successful_query_reports_no_error_and_keeps_its_reason() {
    let original = explain_result_reporting_an_error();

    let restamped = crate::explain_as_successful_query(original.clone());

    assert_eq!(
        restamped.status,
        OperationStatus::Ok,
        "a rejection is the success path, not a command error"
    );
    assert_eq!(restamped.error_count, 0, "no error is reported");
    assert_eq!(restamped.warning_count, 0, "no warning is reported");
    assert_eq!(
        restamped.diagnostics_ref, None,
        "a successful query points at no diagnostics file"
    );
    assert_eq!(
        restamped.diagnostics,
        DiagnosticsReport {
            schema_version: PRODUCT_SCHEMA_VERSION,
            diagnostics: Vec::new(),
            error_count: 0,
            warning_count: 0,
        },
        "the rejection lives in `rejection`; the diagnostics report is OK-empty"
    );
    // The compiler's canonical bytes pass through untouched: only the outcome
    // fields above are re-stamped.
    assert_eq!(
        ExplainRejectionResult {
            status: original.status,
            error_count: original.error_count,
            warning_count: original.warning_count,
            diagnostics_ref: original.diagnostics_ref.clone(),
            diagnostics: original.diagnostics.clone(),
            ..restamped
        },
        original,
        "everything but the outcome fields is the compiler's, verbatim"
    );
}
