// SPDX-License-Identifier: BUSL-1.1

//! The top-level files of `<out>/ccm/` (ADR-0012 §5, ADR-0077 D3;
//! `docs/design/sat-floor-engine.md`, section 5): `ccm.manifest.json`,
//! `ccm.symbols.json`, `partition-manifest.json` and the clause section
//! `ccm.cnf.bin`, plus the top-level artifact hash that binds them.
//!
//! The multi-part emitter calls [`serialize_top_level`] after it has written
//! every partition; [`emit_zero_partition`] calls it with no partitions at
//! all, which is the artifact the SAT engine serves without a decision
//! diagram.

use super::bdd::sha256;
use super::cnf::lower_condition_model;
use super::cnf_bin::{serialize_clause_model, CCM_CLAUSE_FILE_NAME};
use super::multi_part::PARTITION_MANIFEST_FILENAME;
use super::partitioner::partition;
use super::var_order::VarOrderHeuristic;
use super::{
    algorithm_params_pub, hex32, json_line, parse_condition_model, serialize_symbols,
    symbol_name, ConditionExpr, ConditionModel, Construction, CCM_HASH_DOMAIN_TAG,
    CCM_PARTITION_MANIFEST_SCHEMA_VERSION, CCM_SCHEMA_VERSION,
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// `serving_engine` of an artifact the decision diagram serves.
const ENGINE_BDD: &str = "bdd";

/// `serving_engine` of an artifact the SAT engine serves.
const ENGINE_SAT: &str = "sat";

/// What the top-level files describe: the model, its parsed expressions, and
/// the partitions already written for it.
pub(super) struct TopLevelInput<'a> {
    pub(super) model: &'a ConditionModel,
    pub(super) parsed: &'a [ConditionExpr],
    /// The top-level symbol table, sorted and without repeats.
    pub(super) symbols: Vec<(String, String)>,
    pub(super) heuristic: VarOrderHeuristic,
    pub(super) construction: Construction,
    pub(super) partition_names: Vec<String>,
    pub(super) has_bridge: bool,
    /// Raw per-partition hashes, in `partition_names` order.
    pub(super) partition_hashes: &'a [[u8; 32]],
    pub(super) node_count: u64,
    pub(super) var_count: u32,
}

/// The serialized top-level files, ready to write.
pub(super) struct TopLevelFiles {
    manifest: Vec<u8>,
    symbols: Vec<u8>,
    partition_manifest: Vec<u8>,
    clauses: Vec<u8>,
}

impl TopLevelFiles {
    pub(super) fn write(self, dir: &Path) -> Result<()> {
        write_file(dir, "ccm.manifest.json", self.manifest)?;
        write_file(dir, "ccm.symbols.json", self.symbols)?;
        write_file(dir, PARTITION_MANIFEST_FILENAME, self.partition_manifest)?;
        write_file(dir, CCM_CLAUSE_FILE_NAME, self.clauses)
    }
}

/// The sorted union of `tables`, without repeats: the top-level symbol table.
pub(super) fn union_symbols<'a>(
    tables: impl IntoIterator<Item = &'a [(String, String)]>,
) -> Vec<(String, String)> {
    let union: BTreeSet<&(String, String)> = tables.into_iter().flatten().collect();
    union.into_iter().cloned().collect()
}

/// Serialize the four top-level files of `input` and compute the artifact
/// hash over the manifest preimage, the partition-manifest preimage and the
/// partition hashes (ADR-0012 §5 Step 3, under the v3 domain tag).
pub(super) fn serialize_top_level(input: TopLevelInput<'_>) -> Result<TopLevelFiles> {
    let model = input.model;
    let symbols_json = serialize_symbols(&input.symbols)?;
    let clauses = serialize_clause_section(model, input.parsed, &input.symbols)?;
    let clause_sha256 = hex32(&sha256(&clauses));
    let symbols_sha256 = hex32(&sha256(&symbols_json));
    let serving_engine = if input.partition_names.len() == 1 && !input.has_bridge {
        ENGINE_BDD
    } else {
        ENGINE_SAT
    };

    // ADR-0054 §5.4 roster. `root_index` is the constraint's position in
    // `model.constraints`, which `parse_condition_model` preserves as a
    // contiguous block in the root AND-fold. Synthesized cardinality
    // conjuncts are NOT rostered.
    let roster: Vec<ConstraintRosterEntry> = model
        .constraints
        .iter()
        .enumerate()
        .map(|(i, (id, condition))| ConstraintRosterEntry {
            condition,
            id,
            root_index: i as u32,
        })
        .collect();

    let params = algorithm_params_pub(input.heuristic, input.construction);
    let algorithm = input.construction.algorithm_tag();
    let top_manifest_canon = serde_json::to_vec(&TopLevelPreimage {
        algorithm,
        algorithm_params: &params,
        bound_model_hash: &model.bound_model_hash,
        constraints: &roster,
        node_count: input.node_count,
        partition_manifest: PARTITION_MANIFEST_FILENAME,
        schema_version: CCM_SCHEMA_VERSION,
        var_count: input.var_count,
        clause_sha256: &clause_sha256,
        serving_engine,
        symbols_sha256: &symbols_sha256,
    })?;
    // partition-manifest pre-image: canonical JSON WITHOUT
    // `top_level_ccm_hash` per ADR-0012 §5 Step 2.
    let pm_canon = serde_json::to_vec(&PartitionManifestPreimage {
        has_bridge: input.has_bridge,
        partitions: &input.partition_names,
        schema_version: CCM_PARTITION_MANIFEST_SCHEMA_VERSION,
    })?;

    let mut hasher = Sha256::new();
    hasher.update(CCM_HASH_DOMAIN_TAG);
    hasher.update(&top_manifest_canon);
    hasher.update(b"\n");
    hasher.update(&pm_canon);
    hasher.update(b"\n");
    for h in input.partition_hashes {
        hasher.update(h);
    }
    let top_level_ccm_hash: [u8; 32] = hasher.finalize().into();
    let top_level_ccm_hash = hex32(&top_level_ccm_hash);

    let manifest = json_line(&TopLevelManifestOut {
        algorithm,
        algorithm_params: &params,
        bound_model_hash: &model.bound_model_hash,
        ccm_hash: &top_level_ccm_hash,
        constraints: &roster,
        construction_wall_time_us: 0,
        emitted_at: "1970-01-01T00:00:00Z",
        node_count: input.node_count,
        partition_manifest: PARTITION_MANIFEST_FILENAME,
        schema_version: CCM_SCHEMA_VERSION,
        var_count: input.var_count,
        clause_sha256: &clause_sha256,
        serving_engine,
        symbols_sha256: &symbols_sha256,
    })?;
    let partition_manifest = json_line(&PartitionManifestOut {
        has_bridge: input.has_bridge,
        partitions: &input.partition_names,
        schema_version: CCM_PARTITION_MANIFEST_SCHEMA_VERSION,
        top_level_ccm_hash: &top_level_ccm_hash,
    })?;
    Ok(TopLevelFiles {
        manifest,
        symbols: symbols_json,
        partition_manifest,
        clauses,
    })
}

/// Lower the model against the top-level symbol table (symbol `i` is
/// variable `i`) and serialize the clause section.
fn serialize_clause_section(
    model: &ConditionModel,
    parsed: &[ConditionExpr],
    symbols: &[(String, String)],
) -> Result<Vec<u8>> {
    let index: BTreeMap<String, u32> = symbols
        .iter()
        .enumerate()
        .map(|(i, (tag, value))| Ok((symbol_name(tag, value), u32::try_from(i)?)))
        .collect::<Result<_>>()?;
    if index.len() != symbols.len() {
        bail!("two symbols of the model share one name");
    }
    let clause_model = lower_condition_model(
        parsed,
        model.clauses.len(),
        model.constraints.len(),
        &index,
    )
    .context("Failed to lower the model to its clause form")?;
    Ok(serialize_clause_model(&clause_model))
}

/// Emit `model` under `dir` with no partition: the top-level files only, the
/// clause section the sole form of the constraints, `serving_engine` `"sat"`.
pub(super) fn emit_zero_partition(
    model: &ConditionModel,
    dir: &Path,
    heuristic: VarOrderHeuristic,
    construction: Construction,
) -> Result<()> {
    let parsed = parse_condition_model(model)?;
    // The single-partition plan spans every symbol of the model, which is
    // the same top-level symbol table a one-partition emission writes.
    let plan = partition(&parsed, usize::MAX);
    let symbols = union_symbols(
        plan.clusters
            .iter()
            .map(|c| c.variables.as_slice())
            .chain(plan.bridge.iter().map(|b| b.variables.as_slice())),
    );
    let var_count = u32::try_from(symbols.len()).context("symbol count exceeds u32")?;
    let files = serialize_top_level(TopLevelInput {
        model,
        parsed: &parsed,
        symbols,
        heuristic,
        construction,
        partition_names: Vec::new(),
        has_bridge: false,
        partition_hashes: &[],
        node_count: 0,
        var_count,
    })?;
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create CCM dir '{}'", dir.display()))?;
    files.write(dir)
}

// --- canonical JSON structs ---------------------------------------

/// One entry of the ADR-0054 §5.4 constraint roster.
///
/// `root_index` is the constraint's position in the root AND-fold among the
/// authored conjuncts, so a solver core maps back to a constraint id by index
/// (`cfx explain`). Fields are alphabetical, matching every
/// other canonical-JSON struct in this module.
#[derive(Serialize)]
pub(crate) struct ConstraintRosterEntry<'a> {
    pub(crate) condition: &'a str,
    pub(crate) id: &'a str,
    pub(crate) root_index: u32,
}

/// Pre-image of the top-level manifest. ADR-0005 §5 Step 3: elides
/// `ccm_hash`, `construction_wall_time_us`, and `emitted_at`.
///
/// ADR-0054 §5.4: the roster is INSIDE the pre-image, so declaring a
/// constraint rotates `ccm_hash`. It is skipped when empty, which keeps a
/// model that declares no constraint byte-identical to the pre-ADR-0054
/// artifact — the rotation is scoped to models that actually gained policy.
///
/// ADR-0077 D3: `clause_sha256`, `serving_engine` and `symbols_sha256` bind
/// the clause section, the engine and the top-level symbol table to the
/// artifact hash. Members stay in the lexicographic order of ADR-0005 §6.
#[derive(Serialize)]
struct TopLevelPreimage<'a> {
    algorithm: &'a str,
    algorithm_params: &'a BTreeMap<String, String>,
    bound_model_hash: &'a str,
    clause_sha256: &'a str,
    #[serde(skip_serializing_if = "<[ConstraintRosterEntry]>::is_empty")]
    constraints: &'a [ConstraintRosterEntry<'a>],
    node_count: u64,
    partition_manifest: &'a str,
    schema_version: u32,
    serving_engine: &'a str,
    symbols_sha256: &'a str,
    var_count: u32,
}

/// Final top-level `<out>/ccm/ccm.manifest.json` output. Carries the
/// v2 `partition_manifest` field, the ADR-0054 §5.4 constraint roster and
/// the ADR-0077 D3 members; otherwise identical shape to the per-partition
/// manifest.
///
/// The roster is model-global and lives ONLY here — per-partition manifests
/// (`serialize_per_partition_manifest`) are unchanged, which keeps the
/// partitioning scheme out of the constraint-identity decision entirely.
/// Synthesized cardinality conjuncts are deliberately absent from the roster.
#[derive(Serialize)]
struct TopLevelManifestOut<'a> {
    algorithm: &'a str,
    algorithm_params: &'a BTreeMap<String, String>,
    bound_model_hash: &'a str,
    ccm_hash: &'a str,
    clause_sha256: &'a str,
    #[serde(skip_serializing_if = "<[ConstraintRosterEntry]>::is_empty")]
    constraints: &'a [ConstraintRosterEntry<'a>],
    construction_wall_time_us: u64,
    emitted_at: &'a str,
    node_count: u64,
    partition_manifest: &'a str,
    schema_version: u32,
    serving_engine: &'a str,
    symbols_sha256: &'a str,
    var_count: u32,
}

/// Pre-image of `partition-manifest.json` (ADR-0012 §5 Step 2).
/// `top_level_ccm_hash` is elided because the value is what's being
/// computed.
#[derive(Serialize)]
struct PartitionManifestPreimage<'a> {
    has_bridge: bool,
    partitions: &'a [String],
    schema_version: u32,
}

/// Final `partition-manifest.json` output (ADR-0005 Amendment 1 §13).
#[derive(Serialize)]
struct PartitionManifestOut<'a> {
    has_bridge: bool,
    partitions: &'a [String],
    schema_version: u32,
    top_level_ccm_hash: &'a str,
}

// --- helpers ------------------------------------------------------

pub(super) fn write_file(dir: &Path, name: &str, bytes: Vec<u8>) -> Result<()> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("Failed to write '{}'", path.display()))
}
