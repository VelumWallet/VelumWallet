#!/usr/bin/env python3
"""Unit tests for rewrite-python-launcher-shebang.py (no Windows required)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import tempfile
import unittest
import zipfile
from pathlib import Path


def _load():
    path = Path(__file__).with_name("rewrite-python-launcher-shebang.py")
    spec = importlib.util.spec_from_file_location("rewrite_python_launcher_shebang", path)
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(mod)
    return mod


M = _load()


def _fake_launcher(shebang: bytes, pad_to: int = 120) -> bytes:
    body = shebang + (b" " * max(0, pad_to - len(shebang)))
    # Minimal MZ + gap + shebang near start (as setuptools launchers do).
    pe = bytearray(b"MZ") + bytearray(62)  # 64-byte DOS stub-ish prefix
    pe.extend(body)
    pe.extend(b"\x00PAYLOAD")
    return bytes(pe)


class RewriteTests(unittest.TestCase):
    def test_detects_absolute_drive_shebang(self):
        data = _fake_launcher(b"#!C:\\src\\jmwalletd-runtime\\python\\python.exe")
        self.assertTrue(M.has_absolute_shebang(data))

    def test_relative_shebang_ok(self):
        data = _fake_launcher(M.RELATIVE_SHEBANG)
        self.assertFalse(M.has_absolute_shebang(data))

    def test_rewrite_pads_and_clears(self):
        old = b"#!C:\\src\\jmwalletd-runtime\\python\\python.exe"
        data = _fake_launcher(old, pad_to=len(old))
        new = M.rewrite_shebang(data)
        self.assertFalse(M.has_absolute_shebang(new))
        self.assertEqual(len(new), len(data))
        self.assertIn(M.RELATIVE_SHEBANG, new)

    def test_rewrite_file_roundtrip(self):
        old = b"#!C:\\src\\jmwalletd-runtime\\python\\python.exe"
        raw = _fake_launcher(old, pad_to=len(old))
        with tempfile.TemporaryDirectory() as td:
            path = Path(td) / "jmwalletd.exe"
            path.write_bytes(raw)
            rc = M.main(["--rewrite", str(path)])
            self.assertEqual(rc, 0)
            self.assertFalse(M.has_absolute_shebang(path.read_bytes()))
            rc = M.main(["--check", str(path)])
            self.assertEqual(rc, 0)

    def test_check_fails_on_absolute(self):
        raw = _fake_launcher(b"#!C:\\src\\jmwalletd-runtime\\python\\python.exe")
        with tempfile.TemporaryDirectory() as td:
            path = Path(td) / "jm-orderbook-watcher.exe"
            path.write_bytes(raw)
            rc = M.main(["--check", str(path)])
            self.assertEqual(rc, 1)


DISTLIB_T64_STUB_SIZE = 108032  # distlib t64.exe console launcher stub length


def _appended_zip() -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("__main__.py", b"import sys\nfrom jmwalletd.cli import main\nsys.exit(main())\n")
    return buf.getvalue()


def _distlib_style_launcher(shebang: bytes, stub_size: int = DISTLIB_T64_STUB_SIZE) -> bytes:
    r"""PE stub (~108 KiB) + shebang + appended zip, like setuptools Scripts\\*.exe.

    The stub also carries a UTF-16 resource string starting with ``#!`` (as the
    real distlib stub does: ``#!\0\0PATHEXT``) to make sure it is not mistaken
    for the shebang.
    """
    stub = bytearray(b"MZ") + bytearray(stub_size - 2)
    junk = b"#!\x00\x00" + "PATHEXT".encode("utf-16-le")
    stub[70156 : 70156 + len(junk)] = junk
    if not shebang.endswith(b"\n"):
        shebang += b"\n"
    return bytes(stub) + shebang + _appended_zip()


class DistlibLayoutTests(unittest.TestCase):
    ABS = b"#!C:\\src\\jmwalletd-runtime\\python\\python.exe"

    def test_finds_shebang_past_first_kib_before_appended_zip(self):
        data = _distlib_style_launcher(self.ABS)
        span = M._find_shebang_span(data)
        self.assertIsNotNone(span)
        self.assertEqual(span[0], DISTLIB_T64_STUB_SIZE)
        self.assertEqual(data[span[0] : span[1]], self.ABS)
        self.assertEqual(M._appended_zip_start(data), span[1] + 1)

    def test_detects_absolute_shebang_past_first_kib(self):
        self.assertTrue(M.has_absolute_shebang(_distlib_style_launcher(self.ABS)))

    def test_rewrite_late_shebang_pads_and_keeps_zip(self):
        data = _distlib_style_launcher(self.ABS)
        new = M.rewrite_shebang(data)
        self.assertEqual(len(new), len(data))
        self.assertFalse(M.has_absolute_shebang(new))
        span = M._find_shebang_span(new)
        self.assertEqual(span[0], DISTLIB_T64_STUB_SIZE)
        self.assertTrue(new[span[0] : span[1]].startswith(M.RELATIVE_SHEBANG))
        # Stub and appended zip untouched.
        self.assertEqual(new[:DISTLIB_T64_STUB_SIZE], data[:DISTLIB_T64_STUB_SIZE])
        zip_start = M._appended_zip_start(new)
        self.assertEqual(new[zip_start:], data[zip_start:])
        self.assertEqual(zipfile.ZipFile(io.BytesIO(new)).namelist(), ["__main__.py"])

    def test_utf16_junk_in_stub_is_not_a_shebang(self):
        stub_only = _distlib_style_launcher(self.ABS)[:DISTLIB_T64_STUB_SIZE]
        self.assertEqual(M._shebang_candidates(stub_only), [])
        self.assertIsNone(M._find_shebang_span(stub_only))

    def test_cli_rewrite_and_check_late_shebang(self):
        with tempfile.TemporaryDirectory() as td:
            path = Path(td) / "jmwalletd.exe"
            path.write_bytes(_distlib_style_launcher(self.ABS))
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(M.main(["--check", str(path)]), 1)
            self.assertEqual(M.main(["--rewrite", str(path)]), 0)
            self.assertEqual(M.main(["--check", str(path)]), 0)
            raw = path.read_bytes()
            self.assertNotIn(b"C:\\src\\jmwalletd-runtime", raw)
            self.assertIn(M.RELATIVE_SHEBANG, raw[DISTLIB_T64_STUB_SIZE:])

    def test_check_fails_when_dev_marker_remains_outside_shebang(self):
        # Relative shebang, but the baked assemble path still appears elsewhere.
        data = bytearray(_distlib_style_launcher(M.RELATIVE_SHEBANG))
        marker = b"C:\\src\\jmwalletd-runtime\\python\\python.exe"
        data[4096 : 4096 + len(marker)] = marker
        with tempfile.TemporaryDirectory() as td:
            path = Path(td) / "jmwalletd.exe"
            path.write_bytes(bytes(data))
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(M.main(["--check", str(path)]), 1)

    def test_relative_late_shebang_is_portable(self):
        data = _distlib_style_launcher(M.RELATIVE_SHEBANG + b" " * 20)
        self.assertFalse(M.has_absolute_shebang(data))


if __name__ == "__main__":
    raise SystemExit(0 if unittest.main(verbosity=2) is None else 0)
