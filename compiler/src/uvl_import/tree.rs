// SPDX-License-Identifier: BUSL-1.1

//! Design sections 3-4: sections, indentation and the feature tree, read with
//! an explicit stack of frames and no recursion.

use std::collections::HashSet;

use super::expr::parse_constraint;
use super::limits::MAX_TREE_DEPTH;
use super::text::{check_ident, is_blank, is_ident_char, read_identifier, Line};
use super::{
    limit, unsupported, GroupKind, UvlConstraint, UvlFeature, UvlGroup, UvlModel, UvlRefusal,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Namespace,
    Include,
    Features,
    Constraints,
}

#[derive(Clone, Copy)]
enum FrameKind {
    Feature(usize),
    /// A group: its feature's index and the group's index in that feature.
    Group(usize, usize),
}

struct Frame {
    depth: usize,
    kind: FrameKind,
}

/// What a line of the `features` section declares.
enum Item {
    Group(GroupKind),
    Feature(String),
}

struct TreeParser {
    model: UvlModel,
    section: Section,
    seen: Vec<&'static str>,
    stack: Vec<Frame>,
    names: HashSet<String>,
    saw_tab: bool,
    saw_space: bool,
}

/// Parse the non-blank lines of a file into its model.
pub(super) fn parse(lines: &[Line]) -> Result<UvlModel, UvlRefusal> {
    let mut parser = TreeParser {
        model: UvlModel {
            namespace: None,
            features: Vec::new(),
            constraints: Vec::new(),
        },
        section: Section::None,
        seen: Vec::new(),
        stack: Vec::new(),
        names: HashSet::new(),
        saw_tab: false,
        saw_space: false,
    };
    for line in lines {
        let body_at = line.text.find(|c| !is_blank(c)).unwrap_or(0);
        let (lead, rest) = line.text.split_at(body_at);
        let body = rest.trim_end_matches(is_blank);
        parser.note_indentation(lead, line.no)?;
        if lead.is_empty() {
            parser.open_section(body, line.no)?;
        } else {
            parser.indented(lead.len(), body, line.no)?;
        }
    }
    parser.finish()
}

impl TreeParser {
    /// Refuse the first line that makes the file's indentation mix tabs and
    /// spaces.
    fn note_indentation(&mut self, lead: &str, no: usize) -> Result<(), UvlRefusal> {
        self.saw_tab |= lead.contains('\t');
        self.saw_space |= lead.contains(' ');
        if self.saw_tab && self.saw_space {
            return Err(unsupported(no, "mixed indentation"));
        }
        Ok(())
    }

    fn open_section(&mut self, body: &str, no: usize) -> Result<(), UvlRefusal> {
        let word = body.split(is_blank).next().unwrap_or(body);
        let rest = body[word.len()..].trim_start_matches(is_blank);
        let (name, section) = match word {
            "imports" => return Err(unsupported(no, "imports")),
            "namespace" => ("namespace", Section::Namespace),
            "include" => ("include", Section::Include),
            "features" => ("features", Section::Features),
            "constraints" => ("constraints", Section::Constraints),
            other => return Err(unsupported(no, other)),
        };
        if self.seen.contains(&name) {
            return Err(unsupported(no, "duplicate section"));
        }
        self.seen.push(name);
        self.section = section;
        if section != Section::Namespace {
            if !rest.is_empty() {
                return Err(unsupported(no, "unexpected token"));
            }
            return Ok(());
        }
        match read_identifier(rest) {
            Some((ident, "")) => {
                check_ident(ident, no)?;
                self.model.namespace = Some(ident.to_string());
                Ok(())
            }
            _ => Err(unsupported(no, "unexpected token")),
        }
    }

    fn indented(&mut self, depth: usize, body: &str, no: usize) -> Result<(), UvlRefusal> {
        match self.section {
            Section::None | Section::Namespace => Err(unsupported(no, "inconsistent indentation")),
            Section::Include => {
                if body == "Boolean" || body.starts_with("Boolean.") {
                    Ok(())
                } else {
                    Err(unsupported(no, &format!("include {body}")))
                }
            }
            Section::Constraints => {
                let expr = parse_constraint(body, no)?;
                self.model
                    .constraints
                    .push(UvlConstraint { line: no, expr });
                Ok(())
            }
            Section::Features => self.feature_line(depth, body, no),
        }
    }

    fn feature_line(&mut self, depth: usize, body: &str, no: usize) -> Result<(), UvlRefusal> {
        let mut last_popped = None;
        while self.stack.last().is_some_and(|top| top.depth >= depth) {
            last_popped = self.stack.pop().map(|top| top.depth);
        }
        if last_popped.is_some_and(|popped| popped != depth) {
            return Err(unsupported(no, "inconsistent indentation"));
        }
        if self.stack.len() + 1 > MAX_TREE_DEPTH {
            return Err(limit(no, "tree depth"));
        }
        let item = classify(body, no)?;
        let top = self.stack.last().map(|frame| frame.kind);
        match (top, item) {
            (None, Item::Group(_)) | (Some(FrameKind::Group(..)), Item::Group(_)) => {
                Err(unsupported(no, "group without feature"))
            }
            (Some(FrameKind::Feature(_)), Item::Feature(_)) => {
                Err(unsupported(no, "feature without group"))
            }
            (Some(FrameKind::Feature(feature)), Item::Group(kind)) => {
                let groups = &mut self.model.features[feature].groups;
                groups.push(UvlGroup {
                    kind,
                    line: no,
                    children: Vec::new(),
                });
                let kind = FrameKind::Group(feature, groups.len() - 1);
                self.stack.push(Frame { depth, kind });
                Ok(())
            }
            (None, Item::Feature(name)) => {
                if !self.model.features.is_empty() {
                    return Err(unsupported(no, "multiple root features"));
                }
                self.add_feature(name, None, depth, no)
            }
            (Some(FrameKind::Group(feature, group)), Item::Feature(name)) => {
                self.add_feature(name, Some((feature, group)), depth, no)
            }
        }
    }

    fn add_feature(
        &mut self,
        name: String,
        parent: Option<(usize, usize)>,
        depth: usize,
        no: usize,
    ) -> Result<(), UvlRefusal> {
        if !self.names.insert(name.clone()) {
            return Err(unsupported(no, "duplicate feature"));
        }
        let index = self.model.features.len();
        self.model.features.push(UvlFeature {
            name,
            line: no,
            parent: parent.map(|(feature, _)| feature),
            groups: Vec::new(),
        });
        if let Some((feature, group)) = parent {
            self.model.features[feature].groups[group]
                .children
                .push(index);
        }
        self.stack.push(Frame {
            depth,
            kind: FrameKind::Feature(index),
        });
        Ok(())
    }

    /// The checks that need the whole file.
    fn finish(self) -> Result<UvlModel, UvlRefusal> {
        if self.model.features.is_empty() {
            return Err(unsupported(1, "missing root feature"));
        }
        for constraint in &self.model.constraints {
            if constraint.expr.names_unknown(&self.names) {
                return Err(unsupported(constraint.line, "undeclared feature"));
            }
        }
        Ok(self.model)
    }
}

/// Classify the body of a `features` line (design section 4, step 3).
fn classify(body: &str, no: usize) -> Result<Item, UvlRefusal> {
    if body.starts_with('[') {
        return Err(unsupported(no, "group cardinality"));
    }
    let word_end = body.find(|c| !is_ident_char(c)).unwrap_or(body.len());
    let (word, after) = body.split_at(word_end);
    let group = match word {
        "mandatory" => Some(GroupKind::Mandatory),
        "optional" => Some(GroupKind::Optional),
        "alternative" => Some(GroupKind::Alternative),
        "or" => Some(GroupKind::Or),
        _ => None,
    };
    if let Some(kind) = group {
        return if after.is_empty() {
            Ok(Item::Group(kind))
        } else {
            Err(unsupported(no, "unexpected token"))
        };
    }
    if matches!(word, "Boolean" | "Integer" | "Real" | "String")
        && !after.trim_start_matches(is_blank).is_empty()
    {
        return Err(unsupported(no, "typed feature"));
    }
    let Some((name, tail)) = read_identifier(body) else {
        return Err(unsupported(no, "unexpected token"));
    };
    check_ident(name, no)?;
    let tail = tail.trim_start_matches(is_blank);
    let is_cardinality = tail
        .strip_prefix("cardinality")
        .is_some_and(|after| !after.starts_with(is_ident_char));
    if is_cardinality {
        return Err(unsupported(no, "feature cardinality"));
    }
    if tail.is_empty() {
        return Ok(Item::Feature(name.to_string()));
    }
    if !tail.starts_with('{') {
        return Err(unsupported(no, "unexpected token"));
    }
    match block_end(tail) {
        None => Err(unsupported(no, "unterminated attributes")),
        Some(end) if end == tail.len() => Ok(Item::Feature(name.to_string())),
        Some(_) => Err(unsupported(no, "unexpected token")),
    }
}

/// The byte offset just past the `}` that matches the leading `{` of `s`,
/// counting nested braces and skipping quoted text.
fn block_end(s: &str) -> Option<usize> {
    let mut open = 0usize;
    let mut chars = s.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '{' => open += 1,
            '}' => {
                open -= 1;
                if open == 0 {
                    return Some(at + 1);
                }
            }
            '\'' | '"' => {
                if !chars.by_ref().any(|(_, d)| d == c) {
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}
