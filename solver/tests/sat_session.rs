// SPDX-License-Identifier: BUSL-1.1
//
// `SatSession` over the clause section (ADR-0077 D5, D6;
// docs/design/sat-floor-engine.md sections 2, 4 and 7).
//
// Every fixture is a zero-partition artifact: the clause section is the only
// form of the model, so nothing here can be answered from a decision diagram.
// Model R ("rig") is the cpu / psu model of the feature file; model P is the
// pigeonhole problem of eight pigeons in seven holes, which no CDCL solver
// refutes within one learnt clause.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;

use solver::{Ccm, CcmError, Error, NullBackend, SatSession, Session, ValidOptions};

#[path = "fixture_v2.rs"]
mod fixture_v2;

/// A clause group as the tests write it: roster index and clauses of codes.
type Group = (Option<u32>, Vec<Vec<u32>>);

/// Encode a clause section (design section 4). Little-endian throughout.
fn encode_clause_section(symbol_count: u32, aux_count: u32, groups: &[Group]) -> Vec<u8> {
    let clause_count: u32 = groups.iter().map(|(_, c)| c.len() as u32).sum();
    let literal_count: u64 = groups
        .iter()
        .flat_map(|(_, c)| c.iter())
        .map(|clause| clause.len() as u64)
        .sum();
    let mut out = b"CCMC\x01\0\0\0".to_vec();
    out.extend_from_slice(&symbol_count.to_le_bytes());
    out.extend_from_slice(&aux_count.to_le_bytes());
    out.extend_from_slice(&(groups.len() as u32).to_le_bytes());
    out.extend_from_slice(&clause_count.to_le_bytes());
    out.extend_from_slice(&literal_count.to_le_bytes());
    for (roster_index, clauses) in groups {
        out.extend_from_slice(&roster_index.unwrap_or(0xFFFF_FFFF).to_le_bytes());
        out.extend_from_slice(&(clauses.len() as u32).to_le_bytes());
    }
    for (_, clauses) in groups {
        for clause in clauses {
            out.extend_from_slice(&(clause.len() as u32).to_le_bytes());
            for code in clause {
                out.extend_from_slice(&code.to_le_bytes());
            }
        }
    }
    out
}

#[derive(Serialize)]
struct SymbolsOut {
    schema_version: u32,
    variable_order: Vec<String>,
    facet_to_var: BTreeMap<String, u32>,
    var_to_label: Vec<String>,
}

/// A `ccm.symbols.json` over `names`, which the caller lists sorted.
fn symbols_json(names: &[String]) -> Vec<u8> {
    symbols_json_at(names, 2)
}

/// [`symbols_json`] declaring `schema_version` instead of the supported one.
fn symbols_json_at(names: &[String], schema_version: u32) -> Vec<u8> {
    let sym = SymbolsOut {
        schema_version,
        variable_order: names.to_vec(),
        facet_to_var: names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i as u32))
            .collect(),
        var_to_label: names.iter().map(|n| n.replacen('.', "=", 1)).collect(),
    };
    let mut v = serde_json::to_vec(&sym).expect("symbols serialize");
    v.push(b'\n');
    v
}

/// Materialize a zero-partition artifact and load it.
fn load(label: &str, names: &[String], clause_bytes: &[u8], roster_len: u32) -> Ccm {
    try_load(label, &symbols_json(names), clause_bytes, roster_len)
        .expect("zero-partition artifact loads")
}

/// Materialize a zero-partition artifact over `symbols_bytes` and try to load it.
fn try_load(
    label: &str,
    symbols_bytes: &[u8],
    clause_bytes: &[u8],
    roster_len: u32,
) -> Result<Ccm, Error> {
    let base: PathBuf = fixture_v2::unique_temp_dir("configflux-solver-sat-session", label);
    let roster: Vec<fixture_v2::RosterEntry> = (0..roster_len)
        .map(|i| fixture_v2::RosterEntry {
            condition: "cpu == 'highperf' -> psu != 'bronze'".to_string(),
            id: format!("rule_{i}"),
            root_index: i,
        })
        .collect();
    let bound = "0".repeat(64);
    let dir = fixture_v2::materialize_zero_partition_ccm(
        &base,
        symbols_bytes,
        clause_bytes,
        &roster,
        &bound,
    );
    Session::<NullBackend>::load_ccm(&dir)
}

fn rig_names() -> Vec<String> {
    ["cpu.highperf", "cpu.standard", "psu.bronze", "psu.gold"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Model R's groups: `cpu.highperf` excludes `psu.bronze` (roster entry 0),
/// then exactly one value per facet.
fn rig_groups() -> Vec<Group> {
    vec![
        (Some(0), vec![vec![1, 5]]),
        (None, vec![vec![0, 2], vec![1, 3]]),
        (None, vec![vec![4, 6], vec![5, 7]]),
    ]
}

fn rig_session(label: &str, extra: &[Group]) -> SatSession {
    let mut groups = rig_groups();
    groups.extend(extra.iter().cloned());
    let ccm = load(label, &rig_names(), &encode_clause_section(4, 0, &groups), 1);
    SatSession::new(ccm).expect("SAT session loads model R")
}

fn options(list: &[&str]) -> ValidOptions {
    ValidOptions {
        count: list.len(),
        options: list.iter().map(|s| s.to_string()).collect(),
    }
}

fn conflict(facet: &str, value: &str) -> Error {
    Error::Conflict {
        facet: facet.to_string(),
        value: value.to_string(),
    }
}

#[test]
fn req_sel_013_sat_session_serves_apply_retract_and_valid_options() {
    let mut s = rig_session("rig", &[]);
    assert_eq!(s.valid_options("psu"), Ok(options(&["bronze", "gold"])));
    assert_eq!(s.apply("cpu", "highperf"), Ok(()));
    assert_eq!(s.valid_options("psu"), Ok(options(&["gold"])));
    assert_eq!(s.valid_options("cpu"), Ok(options(&["highperf"])));
    assert_eq!(s.apply("psu", "bronze"), Err(conflict("psu", "bronze")));
    assert_eq!(s.valid_options("psu"), Ok(options(&["gold"])));
    assert_eq!(s.retract("psu"), Ok(()));
    let after = s.valid_options("psu").expect("psu answers after retract");
    assert_eq!(after.count, 2, "psu has two valid options again: {after:?}");
    assert_eq!(s.retract("psu"), Ok(()), "retract on an empty stack is a no-op");
    assert_eq!(s.valid_options("psu"), Ok(options(&["bronze", "gold"])));
    assert_eq!(s.valid_options("cpu"), Ok(options(&["highperf", "standard"])));
}

#[test]
fn a_top_level_symbols_schema_outside_the_supported_range_is_refused() {
    // The top-level ccm.symbols.json is digest-checked, then its
    // schema_version must lie inside the supported range: one below it and
    // one above it are each refused, and the supported version loads.
    let names = rig_names();
    let clauses = encode_clause_section(4, 0, &rig_groups());
    for (label, version) in [("schema-below", 1), ("schema-above", 3)] {
        let err = try_load(label, &symbols_json_at(&names, version), &clauses, 1)
            .expect_err("an unsupported symbols schema_version must be refused");
        assert!(
            matches!(err, Error::Ccm(CcmError::UnsupportedSchemaVersion)),
            "schema_version {version} must map to UnsupportedSchemaVersion, got {err:?}"
        );
    }
    try_load("schema-supported", &symbols_json_at(&names, 2), &clauses, 1)
        .expect("the supported symbols schema_version loads");
}

#[test]
fn unknown_facet_and_unknown_option_are_reported_like_the_bdd_session() {
    let mut sat = rig_session("unknown", &[]);
    let ccm = load("unknown-bdd", &rig_names(), &encode_clause_section(4, 0, &rig_groups()), 1);
    let mut bdd = Session::<NullBackend>::new(ccm).expect("diagram session on the same artifact");

    let facet = sat.valid_options("gpu");
    assert_eq!(facet, Err(Error::UnknownFacet("gpu".to_string())));
    assert_eq!(facet, bdd.valid_options("gpu"));
    // A prefix of a facet name is not a facet.
    assert_eq!(sat.valid_options("cp"), Err(Error::UnknownFacet("cp".to_string())));

    let unknown_value = Error::UnknownOption {
        facet: "cpu".to_string(),
        value: "turbo".to_string(),
    };
    assert_eq!(sat.apply("cpu", "turbo"), Err(unknown_value));
    assert_eq!(sat.apply("cpu", "turbo"), bdd.apply("cpu", "turbo"));
    // An unknown facet on `apply` is an unknown option, as on `Session`.
    let unknown_pair = Error::UnknownOption {
        facet: "gpu".to_string(),
        value: "big".to_string(),
    };
    assert_eq!(sat.apply("gpu", "big"), Err(unknown_pair));
    assert_eq!(sat.apply("gpu", "big"), bdd.apply("gpu", "big"));
    // Nothing was pushed: the first retract leaves the full option set.
    assert_eq!(sat.retract("cpu"), Ok(()));
    assert_eq!(sat.valid_options("psu"), Ok(options(&["bronze", "gold"])));
}

#[test]
fn an_empty_group_and_an_empty_clause_load() {
    let mut inert = rig_session("empty-group", &[(None, vec![])]);
    assert_eq!(inert.valid_options("psu"), Ok(options(&["bronze", "gold"])));
    assert_eq!(inert.apply("cpu", "highperf"), Ok(()));
    assert_eq!(inert.valid_options("psu"), Ok(options(&["gold"])));
    assert_eq!(inert.apply("psu", "bronze"), Err(conflict("psu", "bronze")));

    let mut falsum = rig_session("empty-clause", &[(None, vec![vec![]])]);
    for facet in ["cpu", "psu"] {
        assert_eq!(falsum.valid_options(facet), Ok(options(&[])));
    }
    for (facet, value) in [("cpu", "highperf"), ("cpu", "standard"), ("psu", "gold")] {
        assert_eq!(falsum.apply(facet, value), Err(conflict(facet, value)));
    }
    assert_eq!(falsum.valid_options("psu"), Ok(ValidOptions::default()));
}

/// Model P: pigeon `i` in hole `j` is symbol `p<i>.h<j>` = `7 * i + j`.
fn pigeon_session(budget: u64) -> SatSession {
    let names: Vec<String> = (0..8)
        .flat_map(|i| (0..7).map(move |j| format!("p{i}.h{j}")))
        .collect();
    let code = |i: u32, j: u32, neg: u32| ((7 * i + j) << 1) | neg;
    let mut clauses: Vec<Vec<u32>> = (0..8).map(|i| (0..7).map(|j| code(i, j, 0)).collect()).collect();
    for j in 0..7 {
        for i in 0..8 {
            for k in (i + 1)..8 {
                clauses.push(vec![code(i, j, 1), code(k, j, 1)]);
            }
        }
    }
    let bytes = encode_clause_section(56, 0, &[(None, clauses)]);
    let ccm = load("pigeons", &names, &bytes, 0);
    SatSession::with_learnt_budget(ccm, budget).expect("SAT session loads model P")
}

#[test]
fn req_sel_014_an_exhausted_budget_is_an_error_and_leaves_the_session_unchanged() {
    let mut s = pigeon_session(1);
    for _ in 0..2 {
        assert_eq!(s.apply("p0", "h0"), Err(Error::SolverBudgetExhausted));
        assert_eq!(s.valid_options("p0"), Err(Error::SolverBudgetExhausted));
    }
    // A second session on the same model gives the same answers.
    let mut again = pigeon_session(1);
    assert_eq!(again.valid_options("p0"), Err(Error::SolverBudgetExhausted));
    assert_eq!(again.apply("p0", "h0"), Err(Error::SolverBudgetExhausted));
    assert_eq!(
        format!("{}", Error::SolverBudgetExhausted),
        "solver budget exhausted before a verdict"
    );
}

// ---------------------------------------------------------------------------
// Forced-binding inference (ADR-0077 D6;
// docs/design/sat-floor-engine.md section 9)
// ---------------------------------------------------------------------------

fn facets(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn bindings(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(f, v)| (f.to_string(), v.to_string())).collect()
}

#[test]
fn inference_binds_what_the_constraints_force() {
    let mut s = rig_session("infer", &[]);
    assert_eq!(s.apply("cpu", "highperf"), Ok(()));
    assert_eq!(s.infer_forced(&facets(&["cpu", "psu"])), Ok(bindings(&[("psu", "gold")])));
    // The binding was not left on the stack: the selections are those of
    // before the call, so one retract removes `cpu=highperf`.
    assert_eq!(s.valid_options("psu"), Ok(options(&["gold"])));
    assert_eq!(s.retract("psu"), Ok(()));
    assert_eq!(s.valid_options("psu"), Ok(options(&["bronze", "gold"])));
    assert_eq!(s.valid_options("cpu"), Ok(options(&["highperf", "standard"])));
}

/// Symbols `a.x`, `a.y`, `b.x`, `b.y`: exactly one `a`, at most one `b`,
/// `b.y` excluded, `b.x` requires `a.x`.
fn chain_session() -> SatSession {
    let names: Vec<String> = ["a.x", "a.y", "b.x", "b.y"].iter().map(|s| s.to_string()).collect();
    let groups: Vec<Group> = vec![
        (None, vec![vec![0, 2], vec![1, 3]]),
        (None, vec![vec![5, 7]]),
        (None, vec![vec![7]]),
        (None, vec![vec![0, 5]]),
    ];
    let ccm = load("chain", &names, &encode_clause_section(4, 0, &groups), 0);
    SatSession::new(ccm).expect("SAT session loads the chain model")
}

#[test]
fn inference_chains_through_rounds() {
    let mut s = chain_session();
    // Round one leaves `a` open and binds `b` to its only valid option, which
    // is not entailed; round two then binds `a`.
    assert_eq!(
        s.infer_forced(&facets(&["a", "b"])),
        Ok(bindings(&[("b", "x"), ("a", "x")]))
    );
    assert_eq!(s.valid_options("a"), Ok(options(&["x", "y"])));
    assert_eq!(s.valid_options("b"), Ok(options(&["x"])));
}

#[test]
fn inference_on_a_dead_end_returns_no_bindings() {
    let mut s = rig_session("infer-falsum", &[(None, vec![vec![]])]);
    assert_eq!(s.infer_forced(&facets(&["cpu", "psu"])), Ok(Vec::new()));
}

#[test]
fn inference_under_an_exhausted_budget_is_an_error_and_restores_the_stack() {
    let mut s = pigeon_session(1);
    // An unknown facet is reported before any solve, so not as the budget.
    assert_eq!(
        s.infer_forced(&facets(&["p0", "zz"])),
        Err(Error::UnknownFacet("zz".to_string()))
    );
    for _ in 0..2 {
        assert_eq!(s.infer_forced(&facets(&["p0", "p1"])), Err(Error::SolverBudgetExhausted));
        assert_eq!(s.valid_options("p0"), Err(Error::SolverBudgetExhausted));
    }

    // An unknown facet behind a facet that would bind is still reported
    // before any solve, and the selections are those of before the call.
    let mut rig = rig_session("infer-unknown", &[]);
    assert_eq!(rig.apply("cpu", "highperf"), Ok(()));
    assert_eq!(
        rig.infer_forced(&facets(&["psu", "gpu"])),
        Err(Error::UnknownFacet("gpu".to_string()))
    );
    assert_eq!(rig.retract("cpu"), Ok(()));
    assert_eq!(rig.valid_options("psu"), Ok(options(&["bronze", "gold"])));
}
