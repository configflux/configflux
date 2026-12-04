// SPDX-License-Identifier: BUSL-1.1

use std::fs;
use std::path::{Path, PathBuf};

use compiler::ccm_emitter::{emit_ccm_dir, emit_zero_partition_ccm_dir, ConditionModel};
use compiler::product_api::{
    compile_model, CompileModelRequest, OperationStatus, SourceManifestEntry,
    PRODUCT_SCHEMA_VERSION,
};
use sha2::{Digest, Sha256};
use solver::{Ccm, CcmError, OxiddBackend, ServingEngine, Session, SolverBackend};

#[test]
fn emitted_ccm_loads_into_solver_with_symbols() {
    let base = tempdir_for("ccm_emitter_roundtrip");
    let ccm_dir = base.join("ccm");
    let model = ConditionModel::from_clauses(
        "22".repeat(32),
        vec!["a == 'on' && b == 'enabled'".to_string()],
    );

    emit_ccm_dir(&model, &ccm_dir).expect("emit solver-loadable CCM");

    let ccm = Session::<OxiddBackend>::load_ccm(&ccm_dir).expect("load emitted CCM");
    assert_eq!(ccm.bound_model_hash(), [0x22; 32]);

    let symbols = ccm.symbols().expect("symbols should be populated");
    assert_eq!(symbols.var_count(), 2);
    assert_eq!(
        symbols.variable_order().collect::<Vec<_>>(),
        vec!["a.on", "b.enabled"]
    );
    assert_eq!(
        symbols.labels().collect::<Vec<_>>(),
        vec!["a=on", "b=enabled"]
    );
    assert_eq!(symbols.var_for_facet("a.on"), Some(0));
    assert_eq!(symbols.var_for_facet("b.enabled"), Some(1));

    let session = Session::<OxiddBackend>::new(ccm).expect("deserialize emitted BDD");
    let current = session.current();
    assert!(!session.backend().is_false(current));
    assert!(!session.backend().is_true(current));
}

/// ADR-0054 §5.4: a model that DECLARES a constraint must round-trip into the
/// solver.
///
/// This is the pair test, and it earns its place by having caught a real break.
/// The roster lives inside the top-level `ccm_hash` pre-image, and the solver
/// does not trust the emitted `ccm_hash` — it RECONSTRUCTS that pre-image from
/// the parsed manifest and compares. So the emitter's `TopLevelPreimage` and the
/// solver's `TopLevelPreImage` are one contract expressed twice, and a field
/// added to either alone silently makes every constraint-bearing artifact
/// unloadable. The failure does not surface as a hash mismatch either: the
/// loader classifies an unloadable artifact as "no usable model", so the whole
/// selection surface degrades to `E_SELECTION_SOLVER_MODEL_UNAVAILABLE` with
/// nothing pointing at the manifest.
///
/// The constraint-free sibling above cannot catch this, because the roster is
/// omitted entirely when empty — which is exactly what keeps the committed
/// FAMA/SPLOT/synthetic fixtures byte-stable, and exactly what makes their
/// coverage blind here.
#[test]
fn emitted_ccm_with_a_constraint_roster_loads_into_solver() {
    let base = tempdir_for("ccm_emitter_roundtrip_roster");
    let ccm_dir = base.join("ccm");
    let model = ConditionModel {
        bound_model_hash: "44".repeat(32),
        // Symbol-universe contributors: inert tautologies, as `compiler_core`
        // emits for a declared facet's values.
        clauses: vec![
            "environment == 'dev' || environment != 'dev'".to_string(),
            "environment == 'prod' || environment != 'prod'".to_string(),
            "log_level == 'info' || log_level != 'info'".to_string(),
            "log_level == 'debug' || log_level != 'debug'".to_string(),
        ],
        constraints: vec![(
            "prod_forbids_debug".to_string(),
            "environment != 'prod' || log_level != 'debug'".to_string(),
        )],
        cardinality: vec![
            "exactly_one_of(environment == 'dev', environment == 'prod')".to_string(),
            "exactly_one_of(log_level == 'info', log_level == 'debug')".to_string(),
        ],
        facet_domains: Default::default(),
    };

    emit_ccm_dir(&model, &ccm_dir).expect("emit solver-loadable CCM");

    // The load is the assertion: it recomputes the top-level ccm_hash over a
    // pre-image that must include the roster, and fails closed if it does not.
    let ccm = Session::<OxiddBackend>::load_ccm(&ccm_dir).expect("load emitted CCM with roster");
    assert_eq!(ccm.bound_model_hash(), [0x44; 32]);

    let symbols = ccm.symbols().expect("symbols should be populated");
    assert_eq!(symbols.var_count(), 4);

    // The root is a genuine constraint, not a tautology and not a
    // contradiction: the constraint plus cardinality leave `dev` completions
    // satisfiable while forbidding the `(prod, debug)` pair.
    let session = Session::<OxiddBackend>::new(ccm).expect("deserialize emitted BDD");
    let current = session.current();
    assert!(!session.backend().is_false(current));
    assert!(!session.backend().is_true(current));
}

/// ADR-0054 §5.4: the roster is model-global and belongs only to the top-level
/// manifest, so a per-partition manifest carrying one is rejected rather than
/// ignored — a `root_index` scoped to a partition is uninterpretable, and
/// silently dropping it would hand `cfx explain` a roster it could not trust.
#[test]
fn a_per_partition_manifest_carrying_a_roster_is_rejected() {
    let base = tempdir_for("ccm_emitter_roundtrip_partition_roster");
    let ccm_dir = base.join("ccm");
    let model = ConditionModel::from_clauses(
        "66".repeat(32),
        vec!["a == 'on' && b == 'enabled'".to_string()],
    );
    emit_ccm_dir(&model, &ccm_dir).expect("emit solver-loadable CCM");

    // Forge a roster onto the per-partition manifest, which the emitter never
    // writes there.
    let per_partition = ccm_dir.join("partition-0000").join("ccm.manifest.json");
    let raw = fs::read_to_string(&per_partition).expect("read per-partition manifest");
    let forged = raw.replacen(
        "\"construction_wall_time_us\"",
        "\"constraints\":[{\"condition\":\"a != 'on'\",\"id\":\"forged\",\"root_index\":0}],\
         \"construction_wall_time_us\"",
        1,
    );
    assert_ne!(forged, raw, "the forge must actually change the manifest");
    fs::write(&per_partition, forged).expect("write forged manifest");

    assert!(
        Session::<OxiddBackend>::load_ccm(&ccm_dir).is_err(),
        "a per-partition manifest carrying a constraint roster must be rejected"
    );
}

/// The committed shared fixture: three two-value facets and three constraints.
const LABELED_MUS_DEFS: &str = include_str!("../scenarios/s_labeled_mus/00_definitions.json");
const LABELED_MUS_COMPONENTS: &str =
    include_str!("../scenarios/s_labeled_mus/10_components.json");

/// REQ-CCM-005 (ADR-0077 D1, D3): the clause section the compiler writes is
/// the one the solver loads, and an altered clause section or engine is
/// refused when the model is loaded.
#[test]
fn req_ccm_005_clause_section_round_trips_and_tampering_is_refused() {
    let ccm_dir = compile_labeled_mus("req_ccm_005");

    let ccm = Ccm::load_from_cmp(&ccm_dir).expect("the emitted artifact loads");
    assert_eq!(ccm.serving_engine(), ServingEngine::Bdd, "one partition, no bridge");
    let section = ccm.clause_section();
    assert_eq!(section.symbol_count, 6, "three facets of two values");
    assert_eq!(section.symbol_count as usize, ccm.top_symbols().var_count());
    // Six symbol introductions, three constraints, three cardinality groups.
    assert_eq!(section.groups.len(), 12);
    let roster_len = ccm.constraint_roster().len();
    assert_eq!(roster_len, 3);
    let mut rostered: Vec<u32> = section.groups.iter().filter_map(|g| g.roster_index).collect();
    rostered.sort_unstable();
    assert_eq!(rostered, (0..roster_len as u32).collect::<Vec<_>>(), "each index once");

    let clause_path = ccm_dir.join("ccm.cnf.bin");
    let original = fs::read(&clause_path).expect("read the clause section");
    let mut flipped = original.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0x01;
    fs::write(&clause_path, &flipped).expect("write the altered clause section");
    assert_eq!(Ccm::load_from_cmp(&ccm_dir), Err(CcmError::CcmHashMismatch));

    fs::write(&clause_path, &original).expect("restore the clause section");
    Ccm::load_from_cmp(&ccm_dir).expect("the restored artifact loads");
    let manifest_path = ccm_dir.join("ccm.manifest.json");
    let manifest = fs::read_to_string(&manifest_path).expect("read the manifest");
    let forged = manifest.replacen("\"serving_engine\":\"bdd\"", "\"serving_engine\":\"sat\"", 1);
    assert_ne!(forged, manifest, "the forge must change the engine");
    fs::write(&manifest_path, forged).expect("write the forged manifest");
    assert_eq!(Ccm::load_from_cmp(&ccm_dir), Err(CcmError::CcmHashMismatch));
}

/// Compile `compiler/scenarios/s_labeled_mus` into a fresh directory and
/// return the path of its `ccm/` artifact.
fn compile_labeled_mus(label: &str) -> PathBuf {
    let output_dir = tempdir_for(label);
    let result = compile_model(CompileModelRequest {
        schema_version: PRODUCT_SCHEMA_VERSION,
        source_manifest: vec![
            SourceManifestEntry {
                source_id: "scenarios/s_labeled_mus/00_definitions.json".to_string(),
                inline_content: LABELED_MUS_DEFS.to_string(),
            },
            SourceManifestEntry {
                source_id: "scenarios/s_labeled_mus/10_components.json".to_string(),
                inline_content: LABELED_MUS_COMPONENTS.to_string(),
            },
        ],
        output_dir: Some(output_dir.to_string_lossy().into_owned()),
        cluster_size: None,
        bdd_node_budget: None,
        budget: None,
        stamp_time: false,
    });
    assert_eq!(result.status, OperationStatus::Ok, "{:?}", result.verify_report);
    output_dir.join("ccm")
}

/// REQ-CCM-006 (ADR-0077 D1, D3): an artifact without a decision diagram
/// loads only when it names the SAT engine.
#[test]
fn req_ccm_006_zero_partition_artifact_loads_only_as_sat() {
    let base = tempdir_for("req_ccm_006");
    let model = labeled_mus_like_model();
    let zero_dir = base.join("zero").join("ccm");
    let single_dir = base.join("single").join("ccm");
    emit_zero_partition_ccm_dir(&model, &zero_dir).expect("emit the zero-partition artifact");
    emit_ccm_dir(&model, &single_dir).expect("emit the single-partition artifact");

    let partition_manifest = read_json(&zero_dir.join("partition-manifest.json"));
    assert_eq!(partition_manifest["partitions"], serde_json::json!([]));
    assert_eq!(partition_manifest["has_bridge"], serde_json::json!(false));

    let zero = Ccm::load_from_cmp(&zero_dir).expect("the zero-partition artifact loads");
    let single = Ccm::load_from_cmp(&single_dir).expect("the single-partition artifact loads");
    assert_eq!(zero.serving_engine(), ServingEngine::Sat);
    assert_eq!(single.serving_engine(), ServingEngine::Bdd);
    assert_eq!(zero.clause_section(), single.clause_section());
    assert_eq!(zero.top_symbols(), single.top_symbols());
    assert!(zero.bdd().is_none(), "no partition, no decision diagram");
    // The hand-built model is the scenario's: compiling the scenario gives
    // the same clause section.
    let compiled = Ccm::load_from_cmp(&compile_labeled_mus("req_ccm_006_compiled"))
        .expect("the compiled scenario loads");
    assert_eq!(zero.clause_section(), compiled.clause_section());

    // The re-hash below is exact: re-hashing the unchanged engine still loads,
    // so the refusal that follows is the engine rule and not a hash mismatch.
    rewrite_engine_and_rehash(&zero_dir, "sat");
    Ccm::load_from_cmp(&zero_dir).expect("a faithful re-hash still loads");
    rewrite_engine_and_rehash(&zero_dir, "bdd");
    assert_eq!(Ccm::load_from_cmp(&zero_dir), Err(CcmError::ManifestParse));
}

/// The `s_labeled_mus` model in emitter form: one symbol introduction per
/// facet value, the three constraints, one cardinality group per facet. The
/// facets are in name order and their values in declared order, as the
/// compiler writes them.
fn labeled_mus_like_model() -> ConditionModel {
    let facets = [
        ("cooling", ["liquid", "air"]),
        ("cpu", ["standard", "highperf"]),
        ("psu", ["gold", "bronze"]),
    ];
    let clauses = facets
        .iter()
        .flat_map(|(facet, values)| {
            values.iter().map(move |v| format!("{facet} == '{v}' || {facet} != '{v}'"))
        })
        .collect();
    let cardinality = facets
        .iter()
        .map(|(facet, [a, b])| format!("exactly_one_of({facet} == '{a}', {facet} == '{b}')"))
        .collect();
    ConditionModel {
        bound_model_hash: "77".repeat(32),
        clauses,
        constraints: vec![
            (
                "facet_option_domains".to_string(),
                "cpu == 'standard' || cooling == 'liquid' || psu == 'gold'".to_string(),
            ),
            (
                "highperf_requires_gold".to_string(),
                "cpu != 'highperf' || psu != 'bronze'".to_string(),
            ),
            (
                "highperf_requires_liquid".to_string(),
                "cpu != 'highperf' || cooling != 'air'".to_string(),
            ),
        ],
        cardinality,
        facet_domains: Default::default(),
    }
}

fn read_json(path: &Path) -> serde_json::Map<String, serde_json::Value> {
    serde_json::from_slice(&fs::read(path).expect("read json")).expect("parse json")
}

/// Set `serving_engine` on the zero-partition artifact at `ccm_dir` and
/// recompute its artifact hash the way the emitter does (design section 5):
/// the v3 tag, the manifest without its hash and timing members, the
/// partition manifest without its hash, and no partition hashes.
fn rewrite_engine_and_rehash(ccm_dir: &Path, engine: &str) {
    let manifest_path = ccm_dir.join("ccm.manifest.json");
    let pm_path = ccm_dir.join("partition-manifest.json");
    let mut manifest = read_json(&manifest_path);
    let mut pm = read_json(&pm_path);
    manifest.insert("serving_engine".into(), engine.into());
    let mut preimage = manifest.clone();
    for elided in ["ccm_hash", "construction_wall_time_us", "emitted_at"] {
        preimage.remove(elided);
    }
    let mut pm_preimage = pm.clone();
    pm_preimage.remove("top_level_ccm_hash");
    let mut hasher = Sha256::new();
    hasher.update(b"configflux.ccm.v3\n");
    hasher.update(serde_json::to_vec(&preimage).expect("serialize preimage"));
    hasher.update(b"\n");
    hasher.update(serde_json::to_vec(&pm_preimage).expect("serialize preimage"));
    hasher.update(b"\n");
    let hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    manifest.insert("ccm_hash".into(), hash.clone().into());
    pm.insert("top_level_ccm_hash".into(), hash.into());
    fs::write(&manifest_path, serde_json::to_vec(&manifest).expect("encode")).expect("write");
    fs::write(&pm_path, serde_json::to_vec(&pm).expect("encode")).expect("write");
}

// Collision-proof temp-dir naming shared across the compiler integration
// tests; see `temp_dirs.rs`.
#[path = "temp_dirs.rs"]
mod temp_dirs;

fn tempdir_for(test_name: &str) -> PathBuf {
    temp_dirs::unique_temp_dir("configflux-compiler", test_name)
}
