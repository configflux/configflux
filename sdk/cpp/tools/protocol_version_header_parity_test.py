# SPDX-License-Identifier: BUSL-1.1
"""Parity guard for ``sdk/cpp/include/configflux/sdk/protocol_version.h``.

The header is the C++ client's only copy of the protocol ``schema_version``
(ADR-0065 D5, REQ-GATE-018). It is rendered from ``PRODUCT_SCHEMA_VERSION`` in
``compiler/src/product_api.rs`` and checked in, because the checked-in copy is
what both build systems compile and what a CMake consumer receives. This test
fails while that copy differs from what the constant renders, and names the
command that refreshes it.

It reads three declared inputs: the checked-in header, ``product_api.rs`` and
the ``//sdk/cpp:gen_protocol_version_header`` output. The ``product_api.rs``
edge is what makes Bazel re-run this test when the constant moves; without it a
bump would leave the result cached as passed. The genrule output proves the
build graph renders the same bytes the regen runner writes.

The remaining cases exercise the parity logic and the regen runner on
synthetic input, so a guard that stopped detecting drift would fail here rather
than pass in silence.
"""

from __future__ import annotations

import contextlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import protocol_version_header as pvh

_GENERATED_REL = "sdk/cpp/configflux/sdk/protocol_version.h"
_SYNTHETIC_SOURCE = "pub const PRODUCT_SCHEMA_VERSION: u32 = 7;\n"


def _under_bazel() -> bool:
    return bool(os.environ.get("TEST_SRCDIR"))


def _workspace_root() -> Path:
    """The runfiles tree under ``bazel test``, else the enclosing checkout."""

    if _under_bazel():
        return Path(os.environ["TEST_SRCDIR"]) / "_main"
    here = Path(__file__).resolve()
    for candidate in here.parents:
        if (candidate / pvh.PRODUCT_API_REL).is_file():
            return candidate
    raise AssertionError(f"cannot locate the workspace root from {here}")


def _read(rel: str) -> str:
    path = _workspace_root() / rel
    if not path.is_file():
        raise AssertionError(f"{rel} is not a declared input of this test (looked for {path})")
    return path.read_text(encoding="utf-8")


def _quietly(func, *args):
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        return func(*args)


class CheckedInHeaderTest(unittest.TestCase):
    """The shipped header against the constant it is rendered from."""

    def test_checked_in_header_matches_product_schema_version(self):
        problem = pvh.parity_problem(_read(pvh.HEADER_REL), _read(pvh.PRODUCT_API_REL))
        self.assertIsNone(problem, problem)

    def test_header_declares_the_product_schema_version_once(self):
        declared = pvh.declared_header_versions(_read(pvh.HEADER_REL))
        expected = pvh.parse_product_schema_version(_read(pvh.PRODUCT_API_REL))
        self.assertEqual(declared, [expected])

    def test_generated_header_matches_checked_in_copy(self):
        if not _under_bazel() and not (_workspace_root() / _GENERATED_REL).is_file():
            self.skipTest("the genrule output exists only under `bazel test`")
        self.assertEqual(
            _read(_GENERATED_REL),
            _read(pvh.HEADER_REL),
            f"the genrule output differs from the checked-in header; run `{pvh.REGEN_COMMAND}`",
        )


class ParityLogicTest(unittest.TestCase):
    """The comparison the guard relies on, over synthetic input."""

    def test_a_stale_header_is_reported_with_both_versions(self):
        problem = pvh.parity_problem(pvh.render_header(6), _SYNTHETIC_SOURCE)
        self.assertIsNotNone(problem)
        self.assertIn("kProtocolSchemaVersion 6", problem)
        self.assertIn("PRODUCT_SCHEMA_VERSION 7", problem)
        self.assertIn(pvh.REGEN_COMMAND, problem)

    def test_a_hand_edited_header_is_reported_at_the_right_version(self):
        edited = pvh.render_header(7).replace("GENERATED FILE", "EDITED FILE")
        self.assertIsNotNone(pvh.parity_problem(edited, _SYNTHETIC_SOURCE))

    def test_the_current_rendering_passes(self):
        self.assertIsNone(pvh.parity_problem(pvh.render_header(7), _SYNTHETIC_SOURCE))
        self.assertEqual(pvh.declared_header_versions(pvh.render_header(7)), [7])

    def test_only_the_declaration_is_read(self):
        source = (
            "    if request.schema_version != PRODUCT_SCHEMA_VERSION {\n"
            + _SYNTHETIC_SOURCE
            + '        hint: Some(format!("Set it to {PRODUCT_SCHEMA_VERSION}")),\n'
        )
        self.assertEqual(pvh.parse_product_schema_version(source), 7)

    def test_a_missing_or_duplicated_declaration_is_refused(self):
        for source in (
            "",
            _SYNTHETIC_SOURCE * 2,
            "pub const PRODUCT_SCHEMA_VERSION: u64 = 7;\n",
        ):
            with self.subTest(source=source), self.assertRaises(ValueError):
                pvh.parse_product_schema_version(source)

    def test_a_version_outside_uint32_is_refused(self):
        for version in (-1, 0x1_0000_0000):
            with self.subTest(version=version), self.assertRaises(ValueError):
                pvh.render_header(version)


class RegenRunnerTest(unittest.TestCase):
    """What `bazel run //sdk/cpp:regen_protocol_version_header` does."""

    def _workspace(self, tmp: str, header_version: int) -> tuple[Path, Path]:
        root = Path(tmp)
        product_api = root / pvh.PRODUCT_API_REL
        product_api.parent.mkdir(parents=True)
        product_api.write_text(_SYNTHETIC_SOURCE, encoding="utf-8")
        header = root / pvh.HEADER_REL
        header.parent.mkdir(parents=True)
        header.write_text(pvh.render_header(header_version), encoding="utf-8")
        return product_api, header

    def test_regen_rewrites_the_checked_in_copy(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("TEST_TMPDIR")) as tmp:
            _, header = self._workspace(tmp, header_version=6)
            with mock.patch.dict(os.environ, {"BUILD_WORKSPACE_DIRECTORY": tmp}):
                self.assertEqual(_quietly(pvh.main, []), 0)
                self.assertEqual(header.read_text(encoding="utf-8"), pvh.render_header(7))
                self.assertEqual(_quietly(pvh.main, []), 0)
            self.assertIsNone(
                pvh.parity_problem(header.read_text(encoding="utf-8"), _SYNTHETIC_SOURCE)
            )

    def test_an_unreadable_constant_fails_without_writing(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("TEST_TMPDIR")) as tmp:
            product_api, header = self._workspace(tmp, header_version=6)
            product_api.write_text("pub const OTHER: u32 = 7;\n", encoding="utf-8")
            argv = ["--product-api", str(product_api), "--out", str(header)]
            self.assertEqual(_quietly(pvh.main, argv), 1)
            self.assertEqual(header.read_text(encoding="utf-8"), pvh.render_header(6))

    def test_outside_bazel_run_both_paths_are_required(self):
        environment = {
            key: value
            for key, value in os.environ.items()
            if key != "BUILD_WORKSPACE_DIRECTORY"
        }
        with mock.patch.dict(os.environ, environment, clear=True):
            with self.assertRaises(SystemExit):
                _quietly(pvh.main, [])


if __name__ == "__main__":
    unittest.main()
