// SPDX-License-Identifier: BUSL-1.1

//! Writer of the clause section `ccm.cnf.bin` (ADR-0077 D3;
//! `docs/design/sat-floor-engine.md`, section 4).
//!
//! Little-endian throughout: a 32-byte header (magic, format version, three
//! zero bytes, `symbol_count`, `aux_count`, `group_count`, `clause_count`,
//! the 64-bit `literal_count`), then one 8-byte entry per group
//! (`roster_index`, `0xFFFF_FFFF` for none, and the group's clause count),
//! then every clause, group after group, as its length followed by its
//! literal codes. No padding and no trailing bytes. The reader is
//! `solver/src/ccm_clauses.rs`; the two crates share no code.

use super::cnf::ClauseModel;

/// File name of the clause section inside `<out>/ccm/`.
pub(super) const CCM_CLAUSE_FILE_NAME: &str = "ccm.cnf.bin";

/// Magic at offset 0. No other ConfigFlux file format uses it.
pub(super) const CCM_CLAUSE_MAGIC: [u8; 4] = *b"CCMC";

/// Format version at offset 4.
pub(super) const CCM_CLAUSE_FORMAT_VERSION: u8 = 1;

/// Width of the fixed header ahead of the group table.
const HEADER_BYTES: usize = 32;

/// Group-table value of a group outside the constraint roster.
const NO_ROSTER_INDEX: u32 = 0xFFFF_FFFF;

/// Serialize `model` in the layout of design section 4.
///
/// Every count fits its field: the lowering refuses a clause form whose file
/// would exceed the solver's read limit, so no count reaches `u32::MAX`.
pub(super) fn serialize_clause_model(model: &ClauseModel) -> Vec<u8> {
    let clause_count: usize = model.groups.iter().map(|g| g.clauses.len()).sum();
    let literal_count: usize = model
        .groups
        .iter()
        .flat_map(|g| g.clauses.iter())
        .map(Vec::len)
        .sum();
    let mut out = Vec::with_capacity(
        HEADER_BYTES + 8 * model.groups.len() + 4 * (clause_count + literal_count),
    );
    out.extend_from_slice(&CCM_CLAUSE_MAGIC);
    out.push(CCM_CLAUSE_FORMAT_VERSION);
    out.extend_from_slice(&[0, 0, 0]);
    put_u32(&mut out, model.symbol_count);
    put_u32(&mut out, model.aux_count);
    put_u32(&mut out, count(model.groups.len()));
    put_u32(&mut out, count(clause_count));
    out.extend_from_slice(&(literal_count as u64).to_le_bytes());
    for group in &model.groups {
        put_u32(&mut out, group.roster_index.unwrap_or(NO_ROSTER_INDEX));
        put_u32(&mut out, count(group.clauses.len()));
    }
    for clause in model.groups.iter().flat_map(|g| g.clauses.iter()) {
        put_u32(&mut out, count(clause.len()));
        for &lit in clause {
            put_u32(&mut out, lit);
        }
    }
    out
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// A count as its 32-bit field. The lowering's size limit keeps every count
/// far below `u32::MAX`; the debug assertion documents that invariant.
fn count(n: usize) -> u32 {
    debug_assert!(u32::try_from(n).is_ok(), "clause-section count {n} exceeds u32");
    n as u32
}

#[cfg(test)]
mod tests {
    use super::super::cnf::{ClauseGroup, ClauseModel};
    use super::*;

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"))
    }

    /// Design section 3.5: `exactly_one_of(color == 'red', color == 'blue')`
    /// over `color.blue` = 0 and `color.red` = 1, one auxiliary.
    fn worked_example_a() -> ClauseModel {
        ClauseModel {
            symbol_count: 2,
            aux_count: 1,
            groups: vec![ClauseGroup {
                roster_index: None,
                clauses: vec![vec![0, 2, 5], vec![1, 3, 5], vec![0, 3, 4], vec![1, 2, 4], vec![4]],
            }],
        }
    }

    #[test]
    fn worked_example_a_serializes_to_112_bytes() {
        let bytes = serialize_clause_model(&worked_example_a());
        assert_eq!(bytes.len(), 112);
        assert_eq!(&bytes[0..8], b"CCMC\x01\0\0\0");
        assert_eq!(u32_at(&bytes, 8), 2, "symbol_count");
        assert_eq!(u32_at(&bytes, 12), 1, "aux_count");
        assert_eq!(u32_at(&bytes, 16), 1, "group_count");
        assert_eq!(u32_at(&bytes, 20), 5, "clause_count");
        assert_eq!(
            u64::from_le_bytes(bytes[24..32].try_into().expect("8 bytes")),
            13,
            "literal_count"
        );
        assert_eq!(u32_at(&bytes, 32), NO_ROSTER_INDEX, "no roster index");
        assert_eq!(u32_at(&bytes, 36), 5, "the group's clause count");
        let clauses: Vec<u32> = (40..112).step_by(4).map(|at| u32_at(&bytes, at)).collect();
        assert_eq!(
            clauses,
            vec![3, 0, 2, 5, 3, 1, 3, 5, 3, 0, 3, 4, 3, 1, 2, 4, 1, 4],
            "length-prefixed clauses in emission order"
        );
    }

    #[test]
    fn a_rostered_group_writes_its_index_and_an_empty_model_is_the_header() {
        let empty = ClauseModel {
            symbol_count: 3,
            aux_count: 0,
            groups: Vec::new(),
        };
        let bytes = serialize_clause_model(&empty);
        assert_eq!(bytes.len(), HEADER_BYTES);
        assert_eq!(u32_at(&bytes, 8), 3);
        let rostered = ClauseModel {
            symbol_count: 1,
            aux_count: 0,
            groups: vec![ClauseGroup {
                roster_index: Some(7),
                clauses: vec![Vec::new()],
            }],
        };
        let bytes = serialize_clause_model(&rostered);
        assert_eq!(bytes.len(), HEADER_BYTES + 8 + 4);
        assert_eq!(u32_at(&bytes, 32), 7);
        assert_eq!(u32_at(&bytes, 36), 1);
        assert_eq!(u32_at(&bytes, 40), 0, "the empty clause has length 0");
    }
}
