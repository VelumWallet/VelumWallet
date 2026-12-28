#!/usr/bin/env python3
"""Hardening tests for the operator Python scripts.

Covers path-traversal / symlink / injection guards that must hold on any
host: commitment-history init refuses symlinked or missing data dirs,
the orderbook patcher refuses symlinks and ambiguous input and writes
atomically, the launcher shebang tool rejects UNC/POSIX/other-relative
interpreters and symlinked launchers, and the fcntl shim validates its
arguments. No Windows or JoinMarket install required.
"""

from __future__ import annotations

import importlib.util
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, HERE / filename)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _fake_launcher(shebang: bytes) -> bytes:
    pe = bytearray(b"MZ") + bytearray(62)
    pe.extend(shebang + b" " * max(0, 80 - len(shebang)))
    pe.extend(b"\x00PAYLOAD")
    return bytes(pe)


class CommitmentHistoryTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("jm_init", "jm-init-commitment-history.py")

    def test_missing_data_dir_refused(self):
        with tempfile.TemporaryDirectory() as td:
            missing = Path(td) / "nope"
            self.assertEqual(self.mod.main(["-d", str(missing)]), 2)

    def test_file_as_data_dir_refused(self):
        with tempfile.TemporaryDirectory() as td:
            f = Path(td) / "file"
            f.write_text("x")
            self.assertEqual(self.mod.main(["-d", str(f)]), 2)

    def test_symlinked_data_dir_refused(self):
        with tempfile.TemporaryDirectory() as td:
            real = Path(td) / "real"
            real.mkdir()
            link = Path(td) / "link"
            link.symlink_to(real, target_is_directory=True)
            self.assertEqual(self.mod.main(["-d", str(link)]), 2)

    def test_symlinked_cmtdata_refused(self):
        with tempfile.TemporaryDirectory() as td:
            data = Path(td) / "data"
            data.mkdir()
            elsewhere = Path(td) / "elsewhere"
            elsewhere.mkdir()
            (data / "cmtdata").symlink_to(elsewhere, target_is_directory=True)
            self.assertEqual(self.mod.main(["-d", str(data)]), 2)
            self.assertEqual(list(elsewhere.iterdir()), [])

    def test_existing_history_untouched(self):
        with tempfile.TemporaryDirectory() as td:
            hist = Path(td) / "cmtdata" / "commitments.json"
            hist.parent.mkdir(parents=True)
            hist.write_text('{"keep": true}')
            self.assertEqual(self.mod.main(["-d", td]), 0)
            self.assertEqual(hist.read_text(), '{"keep": true}')

    def test_existing_symlink_history_untouched(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "target.json"
            target.write_text("original")
            hist = Path(td) / "cmtdata" / "commitments.json"
            hist.parent.mkdir(parents=True)
            hist.symlink_to(target)
            self.assertEqual(self.mod.main(["-d", td]), 0)
            self.assertEqual(target.read_text(), "original")

    def test_root_refused(self):
        self.assertIsNone(self.mod._validate_data_dir(Path("/")))


class PatchOrderbookTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("patch_ob", "patch-orderbook-watcher-windows.py")

    def _sample(self, td: str) -> Path:
        target = Path(td) / "main.py"
        target.write_text("import signal\n" + self.mod.OLD, encoding="utf-8")
        return target

    def test_symlink_target_refused(self):
        with tempfile.TemporaryDirectory() as td:
            target = self._sample(td)
            link = Path(td) / "link.py"
            link.symlink_to(target)
            self.assertEqual(self.mod.patch_file(link), 2)
            self.assertIn(self.mod.OLD, target.read_text())

    def test_non_python_target_refused(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "main.txt"
            target.write_text(self.mod.OLD)
            self.assertEqual(self.mod.patch_file(target), 2)

    def test_duplicate_block_refused(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "main.py"
            target.write_text(self.mod.OLD + self.mod.OLD)
            self.assertEqual(self.mod.patch_file(target), 2)
            self.assertNotIn(self.mod.MARKER, target.read_text())

    def test_marker_plus_unpatched_block_refused(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "main.py"
            target.write_text("# " + self.mod.MARKER + "\n" + self.mod.OLD)
            self.assertEqual(self.mod.patch_file(target), 2)

    def test_patch_preserves_mode_and_leaves_no_temp(self):
        with tempfile.TemporaryDirectory() as td:
            target = self._sample(td)
            os.chmod(target, 0o640)
            self.assertEqual(self.mod.patch_file(target), 0)
            self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o640)
            self.assertEqual([p.name for p in Path(td).iterdir()], ["main.py"])
            self.assertEqual(self.mod.patch_file(target), 0)  # idempotent


class ShebangTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("rewrite_shebang", "rewrite-python-launcher-shebang.py")

    def test_unc_and_posix_shebangs_are_absolute(self):
        for shebang in (
            rb"#!\\server\share\python.exe",
            b"#!/usr/bin/python3",
            b"#!~/python.exe",
            rb"#!C:\src\jmwalletd-runtime\python\python.exe",
        ):
            self.assertTrue(
                self.mod.has_absolute_shebang(_fake_launcher(shebang)), shebang
            )
            self.assertFalse(
                self.mod.shebang_is_portable(_fake_launcher(shebang)), shebang
            )

    def test_other_relative_interpreter_not_portable(self):
        for shebang in (b"#!python.exe", rb"#!..\pythonw.exe", rb"#!.\python.exe"):
            self.assertFalse(
                self.mod.shebang_is_portable(_fake_launcher(shebang)), shebang
            )

    def test_exact_relative_shebang_portable(self):
        data = _fake_launcher(self.mod.RELATIVE_SHEBANG)
        self.assertTrue(self.mod.shebang_is_portable(data))

    def test_check_rejects_symlinked_launcher(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "jmwalletd.exe"
            target.write_bytes(_fake_launcher(self.mod.RELATIVE_SHEBANG))
            link = Path(td) / "link.exe"
            link.symlink_to(target)
            self.assertEqual(self.mod.main(["--check", str(link)]), 1)

    def test_rewrite_unc_launcher(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "jmwalletd.exe"
            target.write_bytes(_fake_launcher(rb"#!\\server\share\python.exe"))
            self.assertEqual(self.mod.main(["--check", str(target)]), 1)
            self.assertEqual(self.mod.main(["--rewrite", str(target)]), 0)
            self.assertEqual(self.mod.main(["--check", str(target)]), 0)
            self.assertEqual(
                [p.name for p in Path(td).iterdir()], ["jmwalletd.exe"]
            )


class FcntlShimTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("fcntl_shim", "jmwalletd-windows-fcntl.py")

    def test_fileno_validation(self):
        self.assertEqual(self.mod._fileno(3), 3)
        for bad in (-1, True, "3", None):
            with self.assertRaises(ValueError):
                self.mod._fileno(bad)

    def test_operation_validation(self):
        m = self.mod
        self.assertEqual(m._validate_operation(m.LOCK_EX | m.LOCK_NB), 6)
        self.assertEqual(m._validate_operation(m.LOCK_UN), 8)
        for bad in (0, m.LOCK_NB, m.LOCK_SH | m.LOCK_EX, m.LOCK_UN | m.LOCK_NB,
                    16, -1, True, "ex"):
            with self.assertRaises(ValueError, msg=repr(bad)):
                m._validate_operation(bad)


class CliSmokeTests(unittest.TestCase):
    def test_patch_cli_rejects_wrong_arg_count(self):
        r = subprocess.run(
            [sys.executable, str(HERE / "patch-orderbook-watcher-windows.py")],
            capture_output=True,
        )
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
