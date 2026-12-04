// SPDX-License-Identifier: BUSL-1.1
//
// `SatSession::explain_rejection` over the clause section
// (ADR-0077 D7; docs/design/sat-floor-engine.md section 8).
//
// Every fixture is a zero-partition artifact, so no answer here can come from
// a decision diagram. Models R and P are those of `sat_session.rs`: R is the
// cpu / psu model of the feature file, P the pigeonhole problem of eight
// pigeons in seven holes. Model R2 is R with a second rule forbidding the same
// pair, roster entry 1.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;

use solver::{
    Ccm, CoreConstraintKind, Error, LabeledConstraint, LabeledCore, NullBackend, SatSession,
    Session,
};

#[path = "fixture_v2.rs"]
mod fixture_v2;

/// A clause group as the tests write it: roster index and clauses of codes.
type Group = (Option<u32>, Vec<Vec<u32>>);

/// Encode a clause section (design section 4). Little-endian throughout.
/// Copied from `sat_session.rs`.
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
    let sym = SymbolsOut {
        schema_version: 2,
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
    let base: PathBuf = fixture_v2::unique_temp_dir("configflux-solver-sat-explain", label);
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
        &symbols_json(names),
        clause_bytes,
        &roster,
        &bound,
    );
    Session::<NullBackend>::load_ccm(&dir).expect("zero-partition artifact loads")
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

/// Model R2's groups: R plus a twin of rule 0 at roster entry 1.
fn twin_groups() -> Vec<Group> {
    let mut groups = rig_groups();
    groups.push((Some(1), vec![vec![1, 5]]));
    groups
}

/// A session on `groups` over R's symbols with `applied` applied in order.
fn session(label: &str, groups: &[Group], roster_len: u32, applied: &[(&str, &str)]) -> SatSession {
    let ccm = load(label, &rig_names(), &encode_clause_section(4, 0, groups), roster_len);
    let mut s = SatSession::new(ccm).expect("SAT session loads");
    for (facet, value) in applied {
        s.apply(facet, value).expect("the selection applies");
    }
    s
}

/// The core of a rejection, failing the test when there is none.
fn rejection_core(s: &SatSession, facet: &str, option: &str) -> LabeledCore {
    let explanation = s
        .explain_rejection(facet, option)
        .expect("the explanation succeeds");
    assert!(explanation.would_reject, "{facet}={option} is rejected");
    explanation.core.expect("a rejection carries a core")
}

/// The `{facet}.{value}` names of a constraint's atoms.
fn atom_names(c: &LabeledConstraint) -> Vec<String> {
    c.atoms.iter().map(|a| format!("{}.{}", a.facet, a.value)).collect()
}

fn atom_names_of_rejected(core: &LabeledCore) -> String {
    format!("{}.{}", core.rejected.facet, core.rejected.value)
}

fn model_rules(core: &LabeledCore) -> Vec<&LabeledConstraint> {
    core.conflicting_constraints
        .iter()
        .filter(|c| c.kind == CoreConstraintKind::ModelRule)
        .collect()
}

#[test]
fn req_sel_016_sat_explanation_names_the_selection_and_the_roster_constraint() {
    let s = session("req-016", &rig_groups(), 1, &[("cpu", "highperf")]);
    let core = rejection_core(&s, "psu", "bronze");
    assert_eq!(atom_names_of_rejected(&core), "psu.bronze");
    assert_eq!(core.conflicting_constraints.len(), 2, "{core:?}");
    let selection = &core.conflicting_constraints[0];
    assert_eq!(selection.kind, CoreConstraintKind::Selection);
    assert_eq!(atom_names(selection), ["cpu.highperf"]);
    assert_eq!(selection.roster_index, None);
    let rule = &core.conflicting_constraints[1];
    assert_eq!(rule.kind, CoreConstraintKind::ModelRule);
    assert_eq!(rule.roster_index, Some(0));
    assert_eq!(atom_names(rule), ["cpu.highperf", "psu.bronze"]);
    assert!(rule.forbidden.is_empty(), "a SAT model rule forbids no assignment");
    assert!(core.minimal);
}

#[test]
fn an_accepted_option_has_nothing_to_explain() {
    let s = session("accepted", &rig_groups(), 1, &[]);
    let explanation = s.explain_rejection("psu", "gold").expect("the explanation succeeds");
    assert!(!explanation.would_reject);
    assert_eq!(explanation.core, None);
}

#[test]
fn the_core_is_minimal_when_two_rules_forbid_the_same_pair() {
    let first = rejection_core(
        &session("twin-a", &twin_groups(), 2, &[("cpu", "highperf")]),
        "psu",
        "bronze",
    );
    let rules = model_rules(&first);
    assert_eq!(rules.len(), 1, "one of the twin rules is enough: {first:?}");
    assert!(
        matches!(rules[0].roster_index, Some(0) | Some(1)),
        "the rule is one of the twins: {:?}",
        rules[0]
    );
    let second = rejection_core(
        &session("twin-b", &twin_groups(), 2, &[("cpu", "highperf")]),
        "psu",
        "bronze",
    );
    assert_eq!(first, second, "the same state and candidate give the same core");
}

#[test]
fn every_element_of_the_core_is_necessary() {
    let applied = [("cpu", "highperf")];
    let core = rejection_core(&session("necessary", &rig_groups(), 1, &applied), "psu", "bronze");
    assert!(!core.conflicting_constraints.is_empty());
    for (n, element) in core.conflicting_constraints.iter().enumerate() {
        let mut groups = rig_groups();
        let mut kept: Vec<(&str, &str)> = applied.to_vec();
        match element.kind {
            CoreConstraintKind::Selection => {
                let name = atom_names(element);
                kept.retain(|(f, v)| name != [format!("{f}.{v}")]);
            }
            CoreConstraintKind::ModelRule => {
                let index = groups
                    .iter()
                    .position(|(roster, clauses)| {
                        *roster == element.roster_index && group_atoms(clauses) == atom_names(element)
                    })
                    .expect("the model rule is one of the groups");
                groups[index] = (None, vec![]);
            }
        }
        let without = session(&format!("necessary-{n}"), &groups, 1, &kept);
        let explanation = without
            .explain_rejection("psu", "bronze")
            .expect("the explanation succeeds");
        assert!(
            !explanation.would_reject,
            "without {element:?} psu=bronze is accepted"
        );
    }
}

/// The names of the symbols a group's clauses mention, ascending.
fn group_atoms(clauses: &[Vec<u32>]) -> Vec<String> {
    let names = rig_names();
    let mut vars: Vec<usize> = clauses.iter().flatten().map(|&c| (c >> 1) as usize).collect();
    vars.sort_unstable();
    vars.dedup();
    vars.into_iter().map(|v| names[v].clone()).collect()
}

#[test]
fn a_rejection_by_an_unlabeled_group_carries_no_roster_index() {
    let s = session("unlabeled", &rig_groups(), 1, &[("cpu", "standard")]);
    let core = rejection_core(&s, "cpu", "highperf");
    assert_eq!(core.conflicting_constraints.len(), 2, "{core:?}");
    let selection = &core.conflicting_constraints[0];
    assert_eq!(selection.kind, CoreConstraintKind::Selection);
    assert_eq!(atom_names(selection), ["cpu.standard"]);
    let rule = &core.conflicting_constraints[1];
    assert_eq!(rule.kind, CoreConstraintKind::ModelRule);
    assert_eq!(rule.roster_index, None);
    assert_eq!(atom_names(rule), ["cpu.highperf", "cpu.standard"]);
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
fn explanation_under_an_exhausted_budget_is_an_error() {
    let s = pigeon_session(1);
    assert_eq!(s.explain_rejection("p0", "h0"), Err(Error::SolverBudgetExhausted));
    assert_eq!(s.explain_rejection("p0", "h0"), Err(Error::SolverBudgetExhausted));
}

#[test]
fn an_unknown_option_is_reported_as_apply_reports_it() {
    let mut s = session("unknown", &rig_groups(), 1, &[]);
    for (facet, value) in [("cpu", "turbo"), ("gpu", "big")] {
        let explained = s.explain_rejection(facet, value);
        assert!(matches!(explained, Err(Error::UnknownOption { .. })), "{explained:?}");
        assert_eq!(explained, s.apply(facet, value).map(|()| Default::default()));
    }
}
