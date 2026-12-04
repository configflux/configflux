// SPDX-License-Identifier: BUSL-1.1

//! Boolean-level UVL parser (ADR-0079 D2, D3, D6; design `uvl-import.md`
//! sections 2-7 and 11). `parse_uvl` turns a UVL file into a feature tree and
//! its parsed constraints, or refuses it with one line and one construct or
//! limit name.

use std::io::Read;
use std::path::Path;

use anyhow::Context;

mod expr;
pub mod limits;
mod lower;
mod names;
mod text;
mod tree;

pub use expr::Expr;

#[cfg(test)]
mod lower_tests;
#[cfg(test)]
mod refusal_tests;
#[cfg(test)]
mod tests;

/// Why and where a UVL file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvlRefusal {
    /// The 1-based line of the construct or of the limit that was exceeded.
    pub line: usize,
    /// What was refused.
    pub kind: RefusalKind,
}

/// The two refusal forms of design section 7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalKind {
    /// A construct outside the Boolean level, or malformed input, by name.
    Unsupported(String),
    /// A parser limit of `limits`, by its message name.
    Limit(&'static str),
}

/// How a group relates its children to their parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Mandatory,
    Optional,
    Alternative,
    Or,
}

/// One group of a feature; its number is its index in `UvlFeature::groups` + 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvlGroup {
    pub kind: GroupKind,
    pub line: usize,
    /// Indices into `UvlModel::features`, in file order.
    pub children: Vec<usize>,
}

/// One feature; names are stored unquoted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvlFeature {
    pub name: String,
    pub line: usize,
    /// Index into `UvlModel::features`; `None` for the root.
    pub parent: Option<usize>,
    pub groups: Vec<UvlGroup>,
}

/// One parsed constraint line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvlConstraint {
    pub line: usize,
    pub expr: Expr,
}

/// A parsed Boolean-level UVL file. `features` is in file order and index 0 is
/// the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvlModel {
    pub namespace: Option<String>,
    pub features: Vec<UvlFeature>,
    pub constraints: Vec<UvlConstraint>,
}

impl UvlRefusal {
    /// The one-line message for `file`, without a trailing newline.
    pub fn render(&self, file: &str) -> String {
        let line = self.line;
        match &self.kind {
            RefusalKind::Unsupported(name) => {
                format!("{file}:{line}: unsupported UVL construct '{name}'")
            }
            RefusalKind::Limit(name) => format!("{file}:{line}: UVL limit exceeded: {name}"),
        }
    }
}

/// Parse `bytes` as Boolean-level UVL.
pub fn parse_uvl(bytes: &[u8]) -> Result<UvlModel, UvlRefusal> {
    tree::parse(&text::lines(bytes)?)
}

/// Import `bytes` as one model chunk named after `file_stem` (or the UVL
/// namespace): the pretty-printed JSON bytes plus one newline.
pub fn import_uvl(bytes: &[u8], file_stem: &str) -> Result<Vec<u8>, UvlRefusal> {
    let chunk = lower::lower(&parse_uvl(bytes)?, file_stem)?;
    let mut out = serde_json::to_vec_pretty(&chunk).expect("a JSON value always serialises");
    out.push(b'\n');
    Ok(out)
}

/// Import the UVL file `input` and write the chunk to `out`.
///
/// An I/O failure is the outer error; a refusal is the inner `Err` holding its
/// one rendered line, and nothing is written for it.
pub fn import_uvl_file(input: &Path, out: &Path) -> anyhow::Result<Result<(), String>> {
    let file = std::fs::File::open(input)
        .with_context(|| format!("cannot read {}", input.display()))?;
    let mut bytes = Vec::new();
    file.take(limits::MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read {}", input.display()))?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    match import_uvl(&bytes, &stem) {
        Ok(chunk) => {
            std::fs::write(out, chunk)
                .with_context(|| format!("cannot write {}", out.display()))?;
            Ok(Ok(()))
        }
        Err(r) => Ok(Err(r.render(&input.display().to_string()))),
    }
}

fn unsupported(line: usize, name: &str) -> UvlRefusal {
    UvlRefusal {
        line,
        kind: RefusalKind::Unsupported(name.to_string()),
    }
}

fn limit(line: usize, name: &'static str) -> UvlRefusal {
    UvlRefusal {
        line,
        kind: RefusalKind::Limit(name),
    }
}
