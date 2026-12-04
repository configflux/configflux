// SPDX-License-Identifier: BUSL-1.1

//! Reader of the clause section `ccm.cnf.bin` (ADR-0077 D3;
//! `docs/design/sat-floor-engine.md`, section 4).
//!
//! The clause section is the second form of a model's constraints, next to
//! the decision diagram: one group per condition of the model, each group a
//! list of clauses over the top-level symbol table (symbol `i` is variable
//! `i`) and the auxiliaries the lowering created. A literal is coded
//! `var << 1 | neg`.
//!
//! The writer is `compiler/src/ccm_emitter/cnf_bin.rs`; the two crates share
//! no code. Every refusal below is the malformed-binary error the loader
//! already returns for `ccm.bdd.bin`, so the public error set is unchanged.

use crate::ccm::CcmError;

/// Magic at offset 0.
const CLAUSE_MAGIC: &[u8; 4] = b"CCMC";

/// Format version at offset 4.
const CLAUSE_FORMAT_VERSION: u8 = 1;

/// Width of the fixed header ahead of the group table.
const HEADER_BYTES: usize = 32;

/// Width of one group-table entry: `roster_index` and the clause count.
const GROUP_ENTRY_BYTES: u64 = 8;

/// Group-table value of a group outside the constraint roster.
const NO_ROSTER_INDEX: u32 = 0xFFFF_FFFF;

/// One group of the clause section: the clauses one condition of the model
/// lowered to, and the position of that condition in the constraint roster
/// when it is an authored constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseGroup {
    /// Position in the constraint roster, `None` for a group that is not an
    /// authored constraint (the symbol universe, the cardinality conjuncts).
    pub roster_index: Option<u32>,
    /// The group's clauses. Each clause holds strictly ascending literal
    /// codes; the empty clause is the constant false.
    pub clauses: Vec<Vec<u32>>,
}

/// The parsed clause section of a loaded artifact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClauseSection {
    /// Number of symbols, equal to the length of the top-level symbol table.
    pub symbol_count: u32,
    /// Number of auxiliary variables, numbered from `symbol_count` upward.
    pub aux_count: u32,
    /// The groups, in the order of the model's conditions.
    pub groups: Vec<ClauseGroup>,
}

/// Parse `bytes` as a clause section whose symbols are the `top_symbol_count`
/// entries of the top-level symbol table and whose roster indices address a
/// constraint roster of `roster_len` entries.
///
/// Every structural violation of design section 4 is
/// [`CcmError::BddBinParse`], the error a malformed binary section already
/// returns.
pub(crate) fn parse_clause_section(
    bytes: &[u8],
    top_symbol_count: usize,
    roster_len: usize,
) -> Result<ClauseSection, CcmError> {
    decode(bytes, top_symbol_count, roster_len).map_err(|_reason| CcmError::BddBinParse)
}

/// The parse proper. The error names the violated rule, so a test can tell
/// one refusal from another; callers see only [`CcmError::BddBinParse`].
fn decode(
    bytes: &[u8],
    top_symbol_count: usize,
    roster_len: usize,
) -> Result<ClauseSection, &'static str> {
    if bytes.len() < HEADER_BYTES {
        return Err("truncated: shorter than the header");
    }
    if &bytes[0..4] != CLAUSE_MAGIC {
        return Err("bad magic");
    }
    if bytes[4] != CLAUSE_FORMAT_VERSION {
        return Err("unsupported format version");
    }
    if bytes[5..8] != [0, 0, 0] {
        return Err("nonzero reserved bytes");
    }
    let symbol_count = u32_at(bytes, 8);
    let aux_count = u32_at(bytes, 12);
    let group_count = u32_at(bytes, 16);
    let clause_count = u32_at(bytes, 20);
    let literal_count = u64::from_le_bytes(bytes[24..32].try_into().expect("8 bytes"));
    if usize::try_from(symbol_count).ok() != Some(top_symbol_count) {
        return Err("symbol_count differs from the top-level symbol table");
    }

    // The header fixes the file length. Checking it before anything is
    // allocated bounds every capacity below by the bytes actually read.
    let expected = u128::from(HEADER_BYTES as u64)
        + u128::from(GROUP_ENTRY_BYTES) * u128::from(group_count)
        + 4 * u128::from(clause_count)
        + 4 * u128::from(literal_count);
    let actual = bytes.len() as u128;
    if actual < expected {
        return Err("truncated: shorter than the header counts");
    }
    if actual > expected {
        return Err("trailing bytes after the last clause");
    }

    let mut reader = Reader { bytes, pos: HEADER_BYTES };
    let mut seen = vec![false; roster_len];
    let mut table: Vec<(Option<u32>, u32)> = Vec::with_capacity(group_count as usize);
    let mut table_clauses: u64 = 0;
    for _ in 0..group_count {
        let roster = reader.u32()?;
        let clauses = reader.u32()?;
        table_clauses += u64::from(clauses);
        table.push((roster_index(roster, &mut seen)?, clauses));
    }
    if table_clauses != u64::from(clause_count) {
        return Err("group clause counts do not add up to clause_count");
    }

    let var_limit = u64::from(symbol_count) + u64::from(aux_count);
    let mut literals_read: u64 = 0;
    let mut groups = Vec::with_capacity(table.len());
    for (roster_index, clause_total) in table {
        let mut clauses = Vec::with_capacity(clause_total as usize);
        for _ in 0..clause_total {
            let len = reader.u32()?;
            literals_read += u64::from(len);
            if literals_read > literal_count {
                return Err("clause lengths exceed literal_count");
            }
            clauses.push(read_clause(&mut reader, len, var_limit)?);
        }
        groups.push(ClauseGroup {
            roster_index,
            clauses,
        });
    }
    if literals_read != literal_count {
        return Err("clause lengths do not add up to literal_count");
    }
    if reader.pos != bytes.len() {
        return Err("trailing bytes after the last clause");
    }
    Ok(ClauseSection {
        symbol_count,
        aux_count,
        groups,
    })
}

/// Decode one group-table `roster_index`, refusing one that is out of range
/// or that an earlier group already named.
fn roster_index(raw: u32, seen: &mut [bool]) -> Result<Option<u32>, &'static str> {
    if raw == NO_ROSTER_INDEX {
        return Ok(None);
    }
    let slot = seen
        .get_mut(raw as usize)
        .ok_or("roster index not below the roster length")?;
    if *slot {
        return Err("roster index repeated");
    }
    *slot = true;
    Ok(Some(raw))
}

/// Read the `len` literal codes of one clause. Codes must be strictly
/// ascending, name a variable below `var_limit`, and never hold both
/// polarities of one variable (in ascending order those are neighbours).
fn read_clause(reader: &mut Reader<'_>, len: u32, var_limit: u64) -> Result<Vec<u32>, &'static str> {
    let mut clause = Vec::with_capacity(len as usize);
    let mut previous: Option<u32> = None;
    for _ in 0..len {
        let code = reader.u32()?;
        if u64::from(code >> 1) >= var_limit {
            return Err("variable not below symbol_count + aux_count");
        }
        if let Some(prev) = previous {
            if code <= prev {
                return Err("clause codes not strictly ascending");
            }
            if code >> 1 == prev >> 1 {
                return Err("clause holds both polarities of a variable");
            }
        }
        previous = Some(code);
        clause.push(code);
    }
    Ok(clause)
}

/// A bounds-checked cursor over the section bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32, &'static str> {
        let end = self.pos.checked_add(4).ok_or("truncated")?;
        let word = self.bytes.get(self.pos..end).ok_or("truncated")?;
        self.pos = end;
        Ok(u32_at(word, 0))
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clause section in the layout of design section 4.
    fn section(symbols: u32, aux: u32, groups: &[(u32, &[&[u32]])]) -> Vec<u8> {
        let clauses: u32 = groups.iter().map(|(_, c)| c.len() as u32).sum();
        let literals: u64 = groups
            .iter()
            .flat_map(|(_, c)| c.iter())
            .map(|clause| clause.len() as u64)
            .sum();
        let mut out = b"CCMC\x01\0\0\0".to_vec();
        for word in [symbols, aux, groups.len() as u32, clauses] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&literals.to_le_bytes());
        for (roster, c) in groups {
            out.extend_from_slice(&roster.to_le_bytes());
            out.extend_from_slice(&(c.len() as u32).to_le_bytes());
        }
        for clause in groups.iter().flat_map(|(_, c)| c.iter()) {
            out.extend_from_slice(&(clause.len() as u32).to_le_bytes());
            for code in clause.iter() {
                out.extend_from_slice(&code.to_le_bytes());
            }
        }
        out
    }

    /// Design section 3.5: `exactly_one_of(color == 'red', color == 'blue')`.
    fn worked_example_a() -> Vec<u8> {
        section(
            2,
            1,
            &[(NO_ROSTER_INDEX, &[&[0, 2, 5], &[1, 3, 5], &[0, 3, 4], &[1, 2, 4], &[4]])],
        )
    }

    /// Assert `bytes` is refused for `reason`, through the public entry too.
    fn assert_refused(bytes: &[u8], symbols: usize, roster_len: usize, reason: &str) {
        let got = decode(bytes, symbols, roster_len).expect_err("the section must be refused");
        assert!(got.contains(reason), "expected a refusal for {reason:?}, got {got:?}");
        assert_eq!(
            parse_clause_section(bytes, symbols, roster_len),
            Err(CcmError::BddBinParse)
        );
    }

    #[test]
    fn parses_worked_example_a() {
        let bytes = worked_example_a();
        assert_eq!(bytes.len(), 112, "design section 3.5 gives 112 bytes");
        let parsed = parse_clause_section(&bytes, 2, 0).expect("worked example A parses");
        assert_eq!(
            parsed,
            ClauseSection {
                symbol_count: 2,
                aux_count: 1,
                groups: vec![ClauseGroup {
                    roster_index: None,
                    clauses: vec![
                        vec![0, 2, 5],
                        vec![1, 3, 5],
                        vec![0, 3, 4],
                        vec![1, 2, 4],
                        vec![4],
                    ],
                }],
            }
        );
    }

    #[test]
    fn refuses_bad_magic() {
        let mut bytes = worked_example_a();
        bytes[0] = b'X';
        assert_refused(&bytes, 2, 0, "bad magic");
    }

    #[test]
    fn refuses_bad_version() {
        let mut bytes = worked_example_a();
        bytes[4] = 2;
        assert_refused(&bytes, 2, 0, "format version");
    }

    #[test]
    fn refuses_nonzero_reserved() {
        for at in 5..8 {
            let mut bytes = worked_example_a();
            bytes[at] = 1;
            assert_refused(&bytes, 2, 0, "reserved");
        }
    }

    #[test]
    fn refuses_trailing_bytes() {
        let mut bytes = worked_example_a();
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        assert_refused(&bytes, 2, 0, "trailing bytes");
    }

    #[test]
    fn refuses_truncated() {
        let bytes = worked_example_a();
        assert_refused(&bytes[..bytes.len() - 4], 2, 0, "truncated");
        assert_refused(&bytes[..HEADER_BYTES - 1], 2, 0, "truncated");
        // Counts that do not add up are refused even when the file length
        // matches the header: here the group table claims one clause too few
        // and the last clause one literal too many.
        let mut short_table = worked_example_a();
        short_table[36] = 4;
        assert_refused(&short_table, 2, 0, "do not add up to clause_count");
        let mut long_clause = worked_example_a();
        long_clause[104] = 2;
        assert_refused(&long_clause, 2, 0, "exceed literal_count");
    }

    #[test]
    fn refuses_variable_out_of_range() {
        // Variable 3 is the first one past two symbols and one auxiliary.
        let bytes = section(2, 1, &[(NO_ROSTER_INDEX, &[&[0, 6]])]);
        assert_refused(&bytes, 2, 0, "variable not below");
        let in_range = section(2, 1, &[(NO_ROSTER_INDEX, &[&[0, 5]])]);
        assert!(parse_clause_section(&in_range, 2, 0).is_ok());
    }

    #[test]
    fn refuses_unsorted_clause() {
        let bytes = section(2, 1, &[(NO_ROSTER_INDEX, &[&[2, 0]])]);
        assert_refused(&bytes, 2, 0, "strictly ascending");
        let repeated = section(2, 1, &[(NO_ROSTER_INDEX, &[&[2, 2]])]);
        assert_refused(&repeated, 2, 0, "strictly ascending");
    }

    #[test]
    fn refuses_both_polarities() {
        let bytes = section(2, 1, &[(NO_ROSTER_INDEX, &[&[0, 2, 3]])]);
        assert_refused(&bytes, 2, 0, "both polarities");
    }

    #[test]
    fn refuses_repeated_roster_index() {
        let bytes = section(2, 0, &[(0, &[&[0]]), (1, &[]), (0, &[&[2]])]);
        assert_refused(&bytes, 2, 2, "roster index repeated");
        let distinct = section(2, 0, &[(0, &[&[0]]), (1, &[]), (NO_ROSTER_INDEX, &[&[2]])]);
        let parsed = parse_clause_section(&distinct, 2, 2).expect("distinct indices parse");
        let indices: Vec<Option<u32>> = parsed.groups.iter().map(|g| g.roster_index).collect();
        assert_eq!(indices, vec![Some(0), Some(1), None]);
    }

    #[test]
    fn refuses_roster_index_out_of_range() {
        let bytes = section(2, 0, &[(2, &[&[0]])]);
        assert_refused(&bytes, 2, 2, "not below the roster length");
        assert_refused(&bytes, 2, 0, "not below the roster length");
    }

    #[test]
    fn refuses_symbol_count_mismatch() {
        let bytes = worked_example_a();
        assert_refused(&bytes, 3, 0, "symbol_count differs");
        assert_refused(&bytes, 1, 0, "symbol_count differs");
    }
}
