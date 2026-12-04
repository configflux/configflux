# SPDX-License-Identifier: BUSL-1.1
"""Render ``configflux/sdk/protocol_version.h`` from the one protocol constant.

The runtime's request ``schema_version`` is owned by ``PRODUCT_SCHEMA_VERSION``
in ``compiler/src/product_api.rs``. C++ clients used to restate it by hand, and
the copies drifted: the ROS 2 adapters sent a version the release runtime had
stopped accepting, so it refused every request they built. This script renders
the header that replaces those copies, so a C++ client derives the number
instead of copying it (ADR-0065 D5).

It has three callers:

* the ``//sdk/cpp:gen_protocol_version_header`` genrule, which passes
  ``--product-api`` and ``--out``;
* ``bazel run //sdk/cpp:regen_protocol_version_header``, which passes neither
  and rewrites the checked-in copy in the workspace. That copy is the one the
  build compiles, and the one a CMake consumer, who has no Bazel, receives;
* ``//sdk/cpp:protocol_version_header_parity_test``, which imports the
  functions below and fails while the checked-in copy is stale.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path

PRODUCT_API_REL = "compiler/src/product_api.rs"
HEADER_REL = "sdk/cpp/include/configflux/sdk/protocol_version.h"
REGEN_COMMAND = "bazel run //sdk/cpp:regen_protocol_version_header"

_U32_MAX = 0xFFFFFFFF

# The declaration only. product_api.rs also names the identifier in
# comparisons, `format!` arguments and struct literals, any of which an
# unanchored search would match.
_PRODUCT_SCHEMA_VERSION_DECL = re.compile(
    r"^pub const PRODUCT_SCHEMA_VERSION:\s*u32\s*=\s*(\d+)\s*;", re.MULTILINE
)

# What the header declares, read back independently of the template so a
# template that forgot to substitute cannot pass for a current header.
_HEADER_DECL = re.compile(
    r"^inline constexpr uint32_t kProtocolSchemaVersion = (\d+);$", re.MULTILINE
)

_HEADER_TEMPLATE = """\
// SPDX-License-Identifier: BUSL-1.1
//
// GENERATED FILE. Do not edit it by hand.
//
// Rendered from PRODUCT_SCHEMA_VERSION in compiler/src/product_api.rs by
// sdk/cpp/tools/protocol_version_header.py. Refresh it with
//   {regen_command}
// //sdk/cpp:protocol_version_header_parity_test fails while this copy differs
// from what that constant renders.

#pragma once

#include <cstdint>

namespace configflux::sdk {{

// The protocol `schema_version` every runtime request carries. Build request
// JSON from this constant rather than restating the number.
// RuntimeSession::Open compares it with the version the linked runtime reports
// and refuses a runtime that speaks a different one.
inline constexpr uint32_t kProtocolSchemaVersion = {version};

}}  // namespace configflux::sdk
"""


def parse_product_schema_version(source: str) -> int:
    """Return PRODUCT_SCHEMA_VERSION as declared in product_api.rs source text.

    Exactly one declaration must be present. Zero (a rename) or several raise
    rather than fall back to a default: a generator that quietly stops matching
    would still render a header that compiles.
    """

    found = _PRODUCT_SCHEMA_VERSION_DECL.findall(source)
    if len(found) != 1:
        raise ValueError(
            "expected exactly one `pub const PRODUCT_SCHEMA_VERSION: u32 = N;` "
            f"in {PRODUCT_API_REL}, found {len(found)}"
        )
    return int(found[0])


def declared_header_versions(header_text: str) -> list[int]:
    """Every ``kProtocolSchemaVersion`` value the header text declares."""

    return [int(value) for value in _HEADER_DECL.findall(header_text)]


def render_header(version: int) -> str:
    """Return the header text that declares ``version``."""

    if not 0 <= version <= _U32_MAX:
        raise ValueError(f"protocol schema version {version} does not fit in uint32_t")
    return _HEADER_TEMPLATE.format(regen_command=REGEN_COMMAND, version=version)


def parity_problem(header_text: str, product_api_source: str) -> str | None:
    """Explain why ``header_text`` is not the rendering of the source, or None."""

    version = parse_product_schema_version(product_api_source)
    if header_text == render_header(version):
        return None
    declared = ", ".join(str(value) for value in declared_header_versions(header_text))
    return (
        f"{HEADER_REL} declares kProtocolSchemaVersion {declared or '(none)'} "
        f"but {PRODUCT_API_REL} declares PRODUCT_SCHEMA_VERSION {version}, or "
        f"the header text differs from the current template; run `{REGEN_COMMAND}`"
    )


def _default_path(workspace: str | None, rel: str) -> Path | None:
    return Path(workspace) / rel if workspace else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--product-api",
        type=Path,
        help=f"path to {PRODUCT_API_REL} (default under `bazel run`: the workspace copy)",
    )
    parser.add_argument(
        "--out",
        type=Path,
        help=f"header to write (default under `bazel run`: the checked-in {HEADER_REL})",
    )
    args = parser.parse_args(argv)

    workspace = os.environ.get("BUILD_WORKSPACE_DIRECTORY")
    product_api = args.product_api or _default_path(workspace, PRODUCT_API_REL)
    out = args.out or _default_path(workspace, HEADER_REL)
    if product_api is None or out is None:
        parser.error("pass --product-api and --out, or run it with `bazel run`")

    try:
        version = parse_product_schema_version(product_api.read_text(encoding="utf-8"))
        header = render_header(version)
    except (OSError, ValueError) as exc:
        print(f"protocol_version_header: {exc}", file=sys.stderr)
        return 1

    previous = out.read_text(encoding="utf-8") if out.is_file() else None
    if previous == header:
        print(f"{out}: already current (kProtocolSchemaVersion = {version})")
        return 0
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(header)
    print(f"{out}: wrote kProtocolSchemaVersion = {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
