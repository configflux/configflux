// SPDX-License-Identifier: BUSL-1.1
//
// The decision-diagram node budget (ADR-0077 D4; docs/design/sat-floor-engine.md
// section 6). A model whose diagram needs more nodes than the budget, and any
// model under a budget of 0, is written with no partition and names the SAT
// engine; its clause section and top-level symbol table do not move.

use std::fs;
use std::path::{Path, PathBuf};

use compiler::ccm_emitter::{emit_ccm_dir_with_node_budget, ConditionModel};
use compiler::product_api::{
    compile_model, CompileModelRequest, OperationStatus, SourceManifestEntry,
    PRODUCT_SCHEMA_VERSION,
};

#[path = "temp_dirs.rs"]
mod temp_dirs;

const LABELED_MUS_DEFS: &str = include_str!("../scenarios/s_labeled_mus/00_definitions.json");
const LABELED_MUS_COMPONENTS: &str = include_str!("../scenarios/s_labeled_mus/10_components.json");

/// REQ-COMP-061 (ADR-0077 D4): a budget below the diagram's size, and a
/// budget of 0, yield the same clause section with no diagram.
#[test]
fn req_comp_061_a_node_budget_below_the_diagram_yields_a_sat_only_artifact() {
    let full = compile_labeled_mus("req_comp_061_none", None);
    let zero = compile_labeled_mus("req_comp_061_zero", Some(0));
    let one = compile_labeled_mus("req_comp_061_one", Some(1));

    let full_manifest = read_json(&full.join("ccm.manifest.json"));
    assert_eq!(full_manifest["serving_engine"], "bdd");
    let full_partitions = read_json(&full.join("partition-manifest.json"));
    assert_eq!(
        full_partitions["partitions"],
        serde_json::json!(["partition-0000"])
    );
    assert!(full.join("partition-0000").is_dir());

    for sat in [&zero, &one] {
        let manifest = read_json(&sat.join("ccm.manifest.json"));
        assert_eq!(manifest["serving_engine"], "sat", "{}", sat.display());
        let partitions = read_json(&sat.join("partition-manifest.json"));
        assert_eq!(partitions["partitions"], serde_json::json!([]));
        assert_eq!(partitions["has_bridge"], serde_json::json!(false));
        assert!(!sat.join("partition-0000").exists(), "{}", sat.display());
        for file in ["ccm.cnf.bin", "ccm.symbols.json"] {
            assert_eq!(
                fs::read(full.join(file)).expect("read the diagram artifact"),
                fs::read(sat.join(file)).expect("read the SAT-only artifact"),
                "{file} must not depend on the budget"
            );
        }
    }
    assert_eq!(
        dir_bytes(&zero),
        dir_bytes(&one),
        "the SAT-only artifacts agree"
    );
}

/// The budget is an allocation bound: exactly the nodes the unbudgeted build
/// allocates keep the diagram, one fewer does not.
#[test]
fn a_budget_equal_to_the_allocation_keeps_the_diagram() {
    let model = labeled_mus_like_model();
    let base = tempdir_for("node_budget_allocation");
    let allocated = emit_ccm_dir_with_node_budget(
        &model,
        base.join("free"),
        "facet-name-ascending",
        "in-crate",
        None,
    )
    .expect("emit without a budget");
    assert!(
        allocated > 1,
        "the model needs a diagram, got {allocated} nodes"
    );
    assert_eq!(engine_of(&base.join("free")), "bdd");

    let exact = base.join("exact");
    emit_ccm_dir_with_node_budget(
        &model,
        &exact,
        "facet-name-ascending",
        "in-crate",
        Some(allocated),
    )
    .expect("emit with the exact budget");
    assert_eq!(engine_of(&exact), "bdd");
    assert_eq!(dir_bytes(&exact), dir_bytes(&base.join("free")));

    let short = base.join("short");
    emit_ccm_dir_with_node_budget(
        &model,
        &short,
        "facet-name-ascending",
        "in-crate",
        Some(allocated - 1),
    )
    .expect("emit with one node too few");
    assert_eq!(engine_of(&short), "sat");
    assert!(!short.join("partition-0000").exists());
}

/// REQ-COMP-062 (ADR-0077 D4): the CUDD construction refuses an explicit
/// budget and accepts the default.
#[cfg(feature = "cudd")]
#[test]
fn req_comp_062_the_cudd_construction_refuses_an_explicit_node_budget() {
    let model = labeled_mus_like_model();
    let base = tempdir_for("node_budget_cudd");
    let err = emit_ccm_dir_with_node_budget(
        &model,
        base.join("explicit"),
        "facet-name-ascending",
        "cudd",
        Some(1 << 19),
    )
    .expect_err("an explicit budget is refused");
    assert!(
        format!("{err:#}")
            .contains("--bdd-node-budget is not supported with the CUDD construction"),
        "{err:#}"
    );
    assert!(!base.join("explicit").exists(), "refused before any work");
    emit_ccm_dir_with_node_budget(
        &model,
        base.join("default"),
        "facet-name-ascending",
        "cudd",
        None,
    )
    .expect("the default budget is accepted");
    assert_eq!(engine_of(&base.join("default")), "bdd");
}

/// Compile `compiler/scenarios/s_labeled_mus` under `bdd_node_budget` and
/// return the path of its `ccm/` artifact.
fn compile_labeled_mus(label: &str, bdd_node_budget: Option<usize>) -> PathBuf {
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
        bdd_node_budget,
        budget: None,
        stamp_time: false,
    });
    assert_eq!(
        result.status,
        OperationStatus::Ok,
        "{:?}",
        result.verify_report
    );
    output_dir.join("ccm")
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
            values
                .iter()
                .map(move |v| format!("{facet} == '{v}' || {facet} != '{v}'"))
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

fn engine_of(ccm_dir: &Path) -> String {
    read_json(&ccm_dir.join("ccm.manifest.json"))["serving_engine"]
        .as_str()
        .expect("serving_engine is a string")
        .to_string()
}

/// Every file under `dir`, by relative path, with its bytes.
fn dir_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    collect(dir, dir, &mut out);
    out.sort();
    out
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).expect("read the artifact directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            collect(root, &path, out);
        } else {
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .display()
                .to_string();
            out.push((rel, fs::read(&path).expect("read an artifact file")));
        }
    }
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).expect("read a manifest")).expect("parse a manifest")
}

fn tempdir_for(test_name: &str) -> PathBuf {
    temp_dirs::unique_temp_dir("configflux-compiler", test_name)
}
