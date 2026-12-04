// SPDX-License-Identifier: BUSL-1.1

//! Additional unit tests for the v2 multi-part wire-format emitter.
//! Sibling of `multi_part_tests.rs`; covers
//! multi-cluster splits, bridge emission, determinism, aggregation,
//! and the top-level symbols union. Split out per the 400-line
//! sibling-file convention (matches `bdd.rs` + `tests.rs` and
//! `partitioner.rs` + `partitioner_tests.rs`).

use super::multi_part_tests::{
    cross_tree_model, parse_json, six_variable_model, small_model, tempdir_for,
};
use super::*;
use std::fs;

#[test]
fn six_variable_model_with_cluster_size_three_emits_two_partitions_no_bridge() {
    let dir = tempdir_for("six_var_two_parts").join("ccm");
    let model = six_variable_model();
    emit_ccm_dir_with_cluster_size(
        &model,
        &dir,
        "facet-name-ascending",
        "in-crate",
        3,
    )
    .expect("emit multi-partition");

    let pm = parse_json(&fs::read(dir.join("partition-manifest.json")).unwrap());
    let partitions = pm["partitions"]
        .as_array()
        .expect("partitions")
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    // Disjoint groups (a,b,c) and (d,e,f) with cap=3 → exactly 2 clusters.
    assert_eq!(partitions, vec!["partition-0000", "partition-0001"]);
    assert_eq!(pm["has_bridge"], false);
    assert!(dir.join("partition-0000").is_dir());
    assert!(dir.join("partition-0001").is_dir());
    assert!(!dir.join("partition-bridge").exists());
}

#[test]
fn cross_tree_clause_produces_bridge_partition() {
    let dir = tempdir_for("cross_tree_bridge").join("ccm");
    let model = cross_tree_model();
    emit_ccm_dir_with_cluster_size(
        &model,
        &dir,
        "facet-name-ascending",
        "in-crate",
        3,
    )
    .expect("emit cross-tree");

    let pm = parse_json(&fs::read(dir.join("partition-manifest.json")).unwrap());
    assert_eq!(pm["has_bridge"], true);
    let partitions = pm["partitions"]
        .as_array()
        .expect("partitions")
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        partitions.last().expect("non-empty"),
        "partition-bridge",
        "bridge must be the last entry in the partitions list"
    );
    assert!(dir.join("partition-bridge").is_dir());
    assert!(dir.join("partition-bridge").join("ccm.manifest.json").exists());
    assert!(dir.join("partition-bridge").join("ccm.symbols.json").exists());
    assert!(dir.join("partition-bridge").join("ccm.bdd.bin").exists());
}

#[test]
fn emit_is_deterministic_across_repeated_runs() {
    // Same model + same heuristic + same construction must produce
    // bit-identical bytes on every file across two independent emits
    // (ADR-0005 G1 byte-stability).
    let dir_a = tempdir_for("det_a").join("ccm");
    let dir_b = tempdir_for("det_b").join("ccm");
    let model = six_variable_model();

    emit_ccm_dir_with_cluster_size(&model, &dir_a, "facet-name-ascending", "in-crate", 3)
        .expect("emit a");
    emit_ccm_dir_with_cluster_size(&model, &dir_b, "facet-name-ascending", "in-crate", 3)
        .expect("emit b");

    for relpath in &[
        "ccm.manifest.json",
        "ccm.symbols.json",
        "partition-manifest.json",
        "partition-0000/ccm.manifest.json",
        "partition-0000/ccm.symbols.json",
        "partition-0000/ccm.bdd.bin",
        "partition-0001/ccm.manifest.json",
        "partition-0001/ccm.symbols.json",
        "partition-0001/ccm.bdd.bin",
    ] {
        let a = fs::read(dir_a.join(relpath)).expect("read a");
        let b = fs::read(dir_b.join(relpath)).expect("read b");
        assert_eq!(a, b, "{relpath} differs across deterministic emits");
    }
}

#[test]
fn top_level_ccm_hash_changes_when_input_changes() {
    let dir_a = tempdir_for("hash_input_a").join("ccm");
    let dir_b = tempdir_for("hash_input_b").join("ccm");

    emit_ccm_dir(&small_model(), &dir_a).expect("emit a");
    let model_b = ConditionModel::from_clauses(
        "22".repeat(32),
        vec!["x == 'on' && y == 'on'".to_string()],
    );
    emit_ccm_dir(&model_b, &dir_b).expect("emit b");

    let h_a = parse_json(&fs::read(dir_a.join("ccm.manifest.json")).unwrap())["ccm_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let h_b = parse_json(&fs::read(dir_b.join("ccm.manifest.json")).unwrap())["ccm_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(h_a, h_b, "different inputs must produce different ccm_hash");
}

#[test]
fn per_partition_var_and_node_counts_aggregate_to_top_level() {
    let dir = tempdir_for("aggregates").join("ccm");
    let model = six_variable_model();
    emit_ccm_dir_with_cluster_size(&model, &dir, "facet-name-ascending", "in-crate", 3)
        .expect("emit");

    let top = parse_json(&fs::read(dir.join("ccm.manifest.json")).unwrap());
    let p0 = parse_json(
        &fs::read(dir.join("partition-0000").join("ccm.manifest.json")).unwrap(),
    );
    let p1 = parse_json(
        &fs::read(dir.join("partition-0001").join("ccm.manifest.json")).unwrap(),
    );

    let top_var = top["var_count"].as_u64().unwrap();
    let v0 = p0["var_count"].as_u64().unwrap();
    let v1 = p1["var_count"].as_u64().unwrap();
    assert_eq!(top_var, v0 + v1, "var_count must aggregate across partitions");

    let top_nodes = top["node_count"].as_u64().unwrap();
    let n0 = p0["node_count"].as_u64().unwrap();
    let n1 = p1["node_count"].as_u64().unwrap();
    assert_eq!(top_nodes, n0 + n1, "node_count must aggregate across partitions");
}

#[test]
fn top_level_symbols_unions_per_partition_symbols() {
    let dir = tempdir_for("top_symbols_union").join("ccm");
    let model = six_variable_model();
    emit_ccm_dir_with_cluster_size(&model, &dir, "facet-name-ascending", "in-crate", 3)
        .expect("emit");

    let top_sym = parse_json(&fs::read(dir.join("ccm.symbols.json")).unwrap());
    let order = top_sym["variable_order"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(order.len(), 6);
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "top-level variable_order must be sorted");
}

// ---- ADR-0077 D3: clause section, serving engine, zero partitions -------

fn top_manifest(dir: &std::path::Path) -> serde_json::Value {
    parse_json(&fs::read(dir.join("ccm.manifest.json")).expect("read top-level manifest"))
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"))
}

#[test]
fn one_partition_without_a_bridge_names_the_bdd_engine_and_binds_both_files() {
    let dir = tempdir_for("engine_bdd").join("ccm");
    emit_ccm_dir(&small_model(), &dir).expect("emit");
    let top = top_manifest(&dir);
    assert_eq!(top["schema_version"], 3);
    assert_eq!(top["serving_engine"], "bdd");
    let clauses = fs::read(dir.join("ccm.cnf.bin")).expect("the clause section is written");
    let symbols = fs::read(dir.join("ccm.symbols.json")).expect("read symbols");
    assert_eq!(top["clause_sha256"], hex32(&sha256(&clauses)));
    assert_eq!(top["symbols_sha256"], hex32(&sha256(&symbols)));
    assert_eq!(&clauses[0..8], b"CCMC\x01\0\0\0");
    assert_eq!(u32_at(&clauses, 8), 2, "a.on and b.enabled");
    assert_eq!(u32_at(&clauses, 16), 1, "one group per clause");
}

#[test]
fn several_partitions_or_a_bridge_name_the_sat_engine() {
    let models = [
        ("engine_split", six_variable_model()),
        ("engine_bridge", cross_tree_model()),
    ];
    for (label, model) in models {
        let dir = tempdir_for(label).join("ccm");
        emit_ccm_dir_with_cluster_size(&model, &dir, "facet-name-ascending", "in-crate", 3)
            .expect("emit");
        assert_eq!(top_manifest(&dir)["serving_engine"], "sat", "{label}");
    }
}

#[test]
fn the_clause_section_and_top_level_symbols_do_not_depend_on_the_partitioning() {
    let whole = tempdir_for("cnf_whole").join("ccm");
    let split = tempdir_for("cnf_split").join("ccm");
    let zero = tempdir_for("cnf_zero").join("ccm");
    let model = cross_tree_model();
    emit_ccm_dir(&model, &whole).expect("emit one partition");
    emit_ccm_dir_with_cluster_size(&model, &split, "facet-name-ascending", "in-crate", 3)
        .expect("emit with a bridge");
    emit_zero_partition_ccm_dir(&model, &zero).expect("emit zero partitions");
    for name in ["ccm.cnf.bin", "ccm.symbols.json"] {
        let expected = fs::read(whole.join(name)).expect("read");
        assert_eq!(fs::read(split.join(name)).expect("read"), expected, "{name}");
        assert_eq!(fs::read(zero.join(name)).expect("read"), expected, "{name}");
    }
}

#[test]
fn a_zero_partition_artifact_has_no_diagram_and_names_the_sat_engine() {
    let dir = tempdir_for("zero_partition").join("ccm");
    emit_zero_partition_ccm_dir(&six_variable_model(), &dir).expect("emit zero partitions");
    let top = top_manifest(&dir);
    assert_eq!(top["serving_engine"], "sat");
    assert_eq!(top["node_count"], 0);
    assert_eq!(top["var_count"], 6, "var_count is the symbol count");
    let pm = parse_json(&fs::read(dir.join("partition-manifest.json")).expect("read"));
    assert_eq!(pm["partitions"], serde_json::json!([]));
    assert_eq!(pm["has_bridge"], false);
    assert_eq!(pm["top_level_ccm_hash"], top["ccm_hash"]);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("list")
        .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["ccm.cnf.bin", "ccm.manifest.json", "ccm.symbols.json", "partition-manifest.json"]
    );
}

#[test]
fn forced_oversized_cluster_keeps_its_summed_size_for_later_unions() {
    // The oversized clause {a,b,c,d} (4 > cap 3) is force-unioned, so
    // its cluster root must carry the summed size 4. A later clause
    // {d,e} then joins it despite `4 + 3 > cap` because the forced root
    // is already oversized (ADR-0012 §2). If the forced union recorded
    // a smaller size, both roots would look within-cap, the union would
    // be refused, and the clause would land in the bridge instead.
    let clauses: Vec<_> = [
        "a == 'x' && b == 'x' && c == 'x' && d == 'x'",
        "e == 'x' && f == 'x' && g == 'x'",
        "d == 'x' && e == 'x'",
    ]
    .iter()
    .map(|c| crate::conditions::parse_condition_expr(c).expect("parse clause"))
    .collect();
    let plan = super::partitioner::partition(&clauses, 3);
    assert!(plan.bridge.is_none());
    assert_eq!(plan.clusters.len(), 1);
    assert_eq!(plan.clusters[0].clause_indices, vec![0, 1, 2]);
    assert_eq!(plan.clusters[0].variables.len(), 7);
}

#[test]
fn emit_raises_the_advisory_when_partition_rss_reaches_85_percent_of_the_budget() {
    // ADR-0039 §5: the advisory trigger is `budget * 85 / 100` KiB. A
    // budget of half the live RSS puts the trigger at 42.5% of it, which
    // the post-build sample of this same process always reaches; a
    // multiplied trigger (`budget * 85 * 100`) would sit thousands of
    // times above the sample and never fire.
    let Some(rss_now) = crate::proc_rss::read_vm_rss_kib() else {
        return; // no /proc: the post-build sample is absent by design
    };
    let dir = tempdir_for("advisory_rss_budget").join("ccm");
    let outcome = multi_part::emit_multi_part_with_progress(
        &small_model(),
        &dir,
        VarOrderHeuristic::FacetNameAscending,
        Construction::InCrate,
        usize::MAX,
        None,
        Some(rss_now / 2),
        None,
        None,
        None,
    )
    .expect("emit with an RSS budget");
    assert!(
        outcome.cluster_size_too_large,
        "post-build RSS above 0.85 x the budget must raise the advisory"
    );
}
