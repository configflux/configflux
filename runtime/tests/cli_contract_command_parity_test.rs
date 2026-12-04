// SPDX-License-Identifier: BUSL-1.1

//! Pins section 2 of `docs/runtime-cli-contract.md` to the runtime binary it
//! documents (ADR-0067 D3).
//!
//! Section 2 is the command index an integrator lands on. It had drifted from
//! the binary in both directions, missing two real subcommands while another
//! section named one the binary does not have, and it listed commands without
//! showing how to call any of them. This test holds the index to the shipped
//! binary: its rows are exactly the subcommands `runtime --help` lists, less
//! clap's own `help`, and every row links a heading that shows that command's
//! request and response.
//!
//! The binary is the input, not a copy of its command list. The test runs the
//! real `runtime --help`, so a subcommand added, renamed or hidden in
//! `runtime/src/cli_adapter.rs` turns this red until section 2 follows it. The
//! fences the links reach are pinned to the shipped structs by their own
//! guards: the CLI doc's section 10 by `//compiler:runtime_cli_contract_doc_test`
//! and the v2 contract's section 6 by
//! `//compiler:runtime_v2_contract_doc_section6_test`.
//!
//! # Anchors
//!
//! A link resolves only to an explicit `<a id="..."></a>` on a heading line.
//! The anchor a renderer derives from heading text differs between renderers,
//! drops the dot of a section number, so `6.1` and a `61` read alike, and moves
//! whenever a heading is retitled. A link to one would pass here and break for
//! a reader.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

/// Both documents, compiled in so the test carries the exact bytes under
/// review; `compile_data` on the target supplies them.
const CLI_DOC: &str = include_str!("../../docs/runtime-cli-contract.md");
const V2_DOC: &str = include_str!("../../docs/runtime-v2-contract.md");

/// The one other page section 2 links, spelled as the link spells it: both
/// documents sit in `docs/`.
const V2_DOC_LINK: &str = "runtime-v2-contract.md";

const SECTION_2_HEADING: &str = "\n## 2. ";

const WORKED_EXAMPLE_COLUMN: &str = "Worked example";

/// clap adds this subcommand to every command tree. It takes no request, so it
/// has no row.
const CLAP_HELP: &str = "help";

/// The shipped binary, out of this test's runfiles tree.
fn runtime_binary() -> PathBuf {
    let rlocation = std::env::var("RUNTIME_RLOCATION").expect(
        "RUNTIME_RLOCATION is not set; it reaches this test through the `env` attribute on \
         //runtime:cli_contract_command_parity_test",
    );
    let srcdir =
        std::env::var("TEST_SRCDIR").expect("TEST_SRCDIR is not set; run under bazel test");
    let workspace = std::env::var("TEST_WORKSPACE").unwrap_or_else(|_| "_main".to_string());
    let path = PathBuf::from(&srcdir).join(&workspace).join(&rlocation);
    assert!(
        path.is_file(),
        "runtime binary not in the runfiles tree at {path:?}"
    );
    path
}

/// Run the shipped binary with `args`: whether it exited 0, and its stdout.
fn run_runtime(args: &[&str]) -> (bool, String) {
    let output = Command::new(runtime_binary())
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("could not run the runtime binary with {args:?}: {error}"));
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// The subcommand names `runtime --help` lists, less clap's `help`.
///
/// clap prints them under a `Commands:` line, one per line and indented two
/// spaces. A description too long for its line continues further indented, and
/// a blank line ends the list.
fn help_commands() -> BTreeSet<String> {
    let (ok, stdout) = run_runtime(&["--help"]);
    assert!(ok, "`runtime --help` must exit 0");
    let mut lines = stdout
        .lines()
        .skip_while(|line| line.trim_end() != "Commands:");
    assert!(
        lines.next().is_some(),
        "`runtime --help` printed no `Commands:` list:\n{stdout}"
    );
    let commands: BTreeSet<String> = lines
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.strip_prefix("  "))
        .filter(|rest| !rest.starts_with(' '))
        .filter_map(|rest| rest.split_whitespace().next())
        .filter(|name| *name != CLAP_HELP)
        .map(str::to_string)
        .collect();
    assert!(
        !commands.is_empty(),
        "found no subcommand under `Commands:` in:\n{stdout}"
    );
    commands
}

/// The text of section 2, from its heading to the next `## ` heading.
///
/// Fails closed: a renamed heading must not silently disable the pin.
fn section_2() -> &'static str {
    let start = CLI_DOC
        .find(SECTION_2_HEADING)
        .unwrap_or_else(|| panic!("runtime-cli-contract.md must keep a '## 2. ' section"));
    let rest = &CLI_DOC[start + 1..];
    let end = rest[1..].find("\n## ").map_or(rest.len(), |at| at + 1);
    &rest[..end]
}

/// A table line's cells, trimmed, without the outer pipes.
fn cells(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// One command row of section 2's table.
struct Row {
    command: String,
    cells: Vec<String>,
}

/// Section 2's rows, and the index of its `Worked example` column.
///
/// The first column must hold one backticked command name and nothing else, so
/// a row can never pass by mentioning a command in prose.
fn section_2_rows() -> (usize, Vec<Row>) {
    let mut table = section_2()
        .lines()
        .filter(|line| line.trim_start().starts_with('|'));
    let header = table
        .next()
        .map(cells)
        .unwrap_or_else(|| panic!("section 2 must hold the command table"));
    let column = header
        .iter()
        .position(|name| name == WORKED_EXAMPLE_COLUMN)
        .unwrap_or_else(|| {
            panic!("section 2's table must have a '{WORKED_EXAMPLE_COLUMN}' column")
        });
    let separator = table.next().map(cells).unwrap_or_default();
    assert!(
        separator
            .iter()
            .all(|cell| !cell.is_empty() && cell.chars().all(|c| matches!(c, '-' | ':'))),
        "section 2's table header must be followed by its `|---|` separator row"
    );
    let rows = table
        .map(cells)
        .map(|cells| {
            let command = cells[0]
                .strip_prefix('`')
                .and_then(|rest| rest.strip_suffix('`'))
                .filter(|name| !name.is_empty() && !name.contains('`'))
                .unwrap_or_else(|| {
                    panic!(
                        "section 2's first column must hold one backticked command, got '{}'",
                        cells[0]
                    )
                })
                .to_string();
            assert!(
                cells.len() > column,
                "section 2's `{command}` row has no '{WORKED_EXAMPLE_COLUMN}' cell"
            );
            Row { command, cells }
        })
        .collect();
    (column, rows)
}

/// The target of every `[text](target)` link in `cell`.
fn link_targets(cell: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let mut rest = cell;
    while let Some(at) = rest.find("](") {
        let after = &rest[at + 2..];
        let Some(end) = after.find(')') else { break };
        targets.push(&after[..end]);
        rest = &after[end + 1..];
    }
    targets
}

/// The section a link target lands on: its heading line through the line
/// before the next heading of the same or a higher level.
///
/// The target is `#id` in the CLI doc itself or `runtime-v2-contract.md#id`.
/// The id must appear exactly once in its document, as an explicit anchor on a
/// heading line; the error says which of those failed.
fn anchored_section(target: &str) -> Result<&'static str, String> {
    let (page, id) = target
        .split_once('#')
        .ok_or_else(|| "names no #anchor".to_string())?;
    let (doc, name) = match page {
        "" => (CLI_DOC, "runtime-cli-contract.md"),
        V2_DOC_LINK => (V2_DOC, V2_DOC_LINK),
        other => return Err(format!("names '{other}', a page this test does not read")),
    };
    let tag = format!("<a id=\"{id}\"></a>");
    let uses = doc.matches(&tag).count();
    if uses != 1 {
        return Err(format!(
            "is not one anchor: {name} carries {tag} {uses} times"
        ));
    }
    let at = doc.find(&tag).expect("counted above");
    let start = doc[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let level = heading_level(&doc[start..]);
    if level == 0 {
        return Err(format!(
            "is not a heading anchor: {tag} sits on a line of {name} that is not a heading"
        ));
    }
    let mut lines = doc[start..].split_inclusive('\n');
    let mut offset = start + lines.next().map_or(0, str::len);
    let mut in_fence = false;
    for line in lines {
        in_fence ^= line.starts_with("```");
        let depth = heading_level(line);
        if !in_fence && depth > 0 && depth <= level {
            return Ok(&doc[start..offset]);
        }
        offset += line.len();
    }
    Ok(&doc[start..])
}

/// The level of the markdown heading `line` opens, or 0 when it opens none.
fn heading_level(line: &str) -> usize {
    let depth = line.chars().take_while(|c| *c == '#').count();
    if depth > 0 && line[depth..].starts_with(' ') {
        depth
    } else {
        0
    }
}

/// The struct-name stems a command's two envelopes may carry: the command in
/// PascalCase, so `runtime-open` ships `RuntimeOpenRequest`, or that behind a
/// `Runtime` prefix, as `explain-rejection` ships `RuntimeExplainRejectionRequest`.
fn envelope_stems(command: &str) -> [String; 2] {
    let pascal: String = command
        .split('-')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect();
    [pascal.clone(), format!("Runtime{pascal}")]
}

/// Whether `section` introduces a request and a response example of `command`
/// the way both contract documents do: `Request (`X`)` and `Response (`Y`)`.
fn shows_worked_example(section: &str, command: &str) -> bool {
    envelope_stems(command).iter().any(|stem| {
        section.contains(&format!("Request (`{stem}Request`)"))
            && section.contains(&format!("Response (`{stem}Result`)"))
    })
}

/// A backticked token shaped like a subcommand name: lowercase words joined by
/// single hyphens, so neither a flag nor a snake_case field matches.
fn is_command_shaped(token: &str) -> bool {
    token.contains('-')
        && !token.starts_with('-')
        && !token.ends_with('-')
        && !token.contains("--")
        && token
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[test]
fn section_2_lists_exactly_the_subcommands_runtime_help_exposes() {
    let help = help_commands();
    let (_, rows) = section_2_rows();
    let mut documented = BTreeSet::new();
    for row in &rows {
        assert!(
            documented.insert(row.command.clone()),
            "section 2 lists `{}` twice",
            row.command
        );
    }
    let missing: Vec<&String> = help.difference(&documented).collect();
    let extra: Vec<&String> = documented.difference(&help).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "section 2 of docs/runtime-cli-contract.md must list exactly the subcommands \
         `runtime --help` lists, less clap's `help`. It has no row for {missing:?}, which the \
         binary lists, and rows for {extra:?}, which the binary does not. A hidden alias is named \
         inside its command's row, never given one"
    );
}

#[test]
fn every_section_2_row_links_a_worked_request_and_response() {
    let (column, rows) = section_2_rows();
    let mut failures = Vec::new();
    for row in &rows {
        let command = &row.command;
        let worked = link_targets(&row.cells[column]);
        if worked.len() != 1 {
            failures.push(format!(
                "`{command}`: its '{WORKED_EXAMPLE_COLUMN}' cell holds {} links, not one",
                worked.len()
            ));
        }
        for target in row.cells.iter().flat_map(|cell| link_targets(cell)) {
            match anchored_section(target) {
                Err(why) => failures.push(format!("`{command}` links `{target}`, which {why}")),
                Ok(section) if worked == [target] && !shows_worked_example(section, command) => {
                    failures.push(format!(
                        "`{command}` links `{target}`, whose section introduces no \
                         `Request (`...`)` and `Response (`...`)` example of `{command}`"
                    ))
                }
                Ok(_) => {}
            }
        }
    }
    assert!(
        failures.is_empty(),
        "every row of section 2 must link, in its '{WORKED_EXAMPLE_COLUMN}' column, the explicit \
         heading anchor of that command's worked request and response:\n{}",
        failures.join("\n")
    );
}

/// A hidden alias has no row, so section 2 names it inside its command's row.
/// Every command-shaped name a row mentions that `--help` does not list must be
/// one the binary accepts, as another name for that row's command: clap's
/// usage line for an alias names the command it runs.
#[test]
fn every_alias_section_2_names_runs_its_rows_command() {
    let help = help_commands();
    let (column, rows) = section_2_rows();
    let mut checked = 0usize;
    for row in &rows {
        let prose = row
            .cells
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != 0 && *index != column);
        for (_, cell) in prose {
            for token in cell.split('`').skip(1).step_by(2) {
                if !is_command_shaped(token) || help.contains(token) {
                    continue;
                }
                let (ok, stdout) = run_runtime(&[token, "--help"]);
                let runs = stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("Usage: "))
                    .and_then(|usage| usage.split_whitespace().nth(1));
                assert!(
                    ok && runs == Some(row.command.as_str()),
                    "section 2's `{}` row names `{token}`, but the binary does not run `{}` for \
                     it: `runtime {token} --help` exited {} with usage command {runs:?}",
                    row.command,
                    row.command,
                    if ok { "0" } else { "non-zero" }
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 1,
        "section 2 names no hidden alias. `set-many-atomic`, the alias runtime/src/cli_adapter.rs \
         gives `set-parameters-atomically`, belongs in that command's row"
    );
}
