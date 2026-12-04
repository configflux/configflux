// SPDX-License-Identifier: BUSL-1.1
//
// ADR-0077 D9: the runtime checks constraints only against a decision diagram.
// A model whose artifact names the SAT engine carries none, so every surface
// that loads the artifact for a constraint check refuses it with one code of
// its own instead of failing on the missing diagram.

use compiler::product_api::{Diagnostic, DiagnosticSeverity};
use compiler::runtime_api::E_RUNTIME_OPEN_SOLVER_ENGINE_UNSUPPORTED;
use solver::{Ccm, ServingEngine};

/// The refusal diagnostic, `Some` exactly when `ccm` is served by the SAT
/// engine. Callers return it through their own error path immediately after
/// loading the artifact and before any other use of it.
pub(crate) fn sat_engine_refusal(ccm: &Ccm) -> Option<Diagnostic> {
    if ccm.serving_engine() != ServingEngine::Sat {
        return None;
    }
    Some(Diagnostic {
        code: E_RUNTIME_OPEN_SOLVER_ENGINE_UNSUPPORTED.to_string(),
        severity: DiagnosticSeverity::Error,
        message: "the model is served by the SAT engine, which the runtime does not support"
            .to_string(),
        source_id: None,
        entity_path: Some("runtime_open_request.ccm_ref".to_string()),
        hint: Some(
            "Compile the model so that it keeps its decision diagram (a larger \
             --bdd-node-budget, or a model that fits one partition) and open that artifact"
                .to_string(),
        ),
    })
}
