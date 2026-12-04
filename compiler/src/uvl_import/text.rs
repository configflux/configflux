// SPDX-License-Identifier: BUSL-1.1

//! Design section 2: bytes to numbered, comment-free, non-blank lines; and the
//! identifier forms shared by the feature tree and the constraints.

use super::limits::{MAX_IDENT_BYTES, MAX_INPUT_BYTES};
use super::{limit, unsupported, UvlRefusal};

/// One non-blank line: its 1-based number and its text, comments replaced by
/// spaces and the trailing `\r` dropped.
pub(super) struct Line {
    pub no: usize,
    pub text: String,
}

/// A space or a tab.
pub(super) fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// A character of a bare identifier: ASCII letter or digit, `_`, `.`, or any
/// non-ASCII character.
pub(super) fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '.' || !c.is_ascii()
}

/// Read one identifier, bare or double-quoted (no escapes), off the front of
/// `s`. Returns its name and the text after it, or `None` when `s` does not
/// start with a non-empty identifier.
pub(super) fn read_identifier(s: &str) -> Option<(&str, &str)> {
    if let Some(inner) = s.strip_prefix('"') {
        let end = inner.find('"').filter(|&end| end > 0)?;
        return Some((&inner[..end], &inner[end + 1..]));
    }
    let end = s.find(|c| !is_ident_char(c)).unwrap_or(s.len());
    (end > 0).then(|| (&s[..end], &s[end..]))
}

/// Refuse an identifier name over `MAX_IDENT_BYTES`.
pub(super) fn check_ident(name: &str, line: usize) -> Result<(), UvlRefusal> {
    if name.len() > MAX_IDENT_BYTES {
        return Err(limit(line, "identifier length"));
    }
    Ok(())
}

/// Split `bytes` into the non-blank lines of the file (design section 2).
pub(super) fn lines(bytes: &[u8]) -> Result<Vec<Line>, UvlRefusal> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(limit(1, "input size"));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| {
        let newlines = bytes[..e.valid_up_to()]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        unsupported(1 + newlines, "non-UTF-8 input")
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    let mut open_comment: Option<usize> = None;
    for (index, raw) in text.split('\n').enumerate() {
        let no = index + 1;
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let cleaned = strip_comments(raw, no, &mut open_comment)?;
        if !cleaned.chars().all(is_blank) {
            out.push(Line { no, text: cleaned });
        }
    }
    match open_comment {
        Some(line) => Err(unsupported(line, "unterminated comment")),
        None => Ok(out),
    }
}

/// One left-to-right scan of a line: strings are kept, comments become spaces.
/// `open_comment` holds the line a block comment opened on while one is open.
fn strip_comments(
    raw: &str,
    no: usize,
    open_comment: &mut Option<usize>,
) -> Result<String, UvlRefusal> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if open_comment.is_some() {
            if c == '*' && chars.as_str().starts_with('/') {
                chars.next();
                out.push_str("  ");
                *open_comment = None;
            } else {
                out.push(' ');
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                out.push(c);
                let mut closed = false;
                for d in chars.by_ref() {
                    out.push(d);
                    if d == c {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err(unsupported(no, "unterminated string"));
                }
            }
            '/' if chars.as_str().starts_with('/') => {
                out.push(' ');
                for _ in chars.by_ref() {
                    out.push(' ');
                }
            }
            '/' if chars.as_str().starts_with('*') => {
                chars.next();
                out.push_str("  ");
                *open_comment = Some(no);
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}
