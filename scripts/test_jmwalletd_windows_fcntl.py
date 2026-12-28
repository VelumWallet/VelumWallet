"""Unit tests for the Windows fcntl shim's fd/file-object handling.

JoinMarket calls ``fcntl.flock(handle, LOCK_EX)`` with a file object
(``utxo_metadata._exclusive_file_lock``). POSIX flock accepts a file object
or an integer fd; the shim must do the same. These tests run on POSIX and
do not require Windows or a full daemon.
"""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

import importlib.util


def _load_shim():
    path = Path(__file__).resolve().parent / "jmwalletd-windows-fcntl.py"
    spec = importlib.util.spec_from_file_location("jmwalletd_windows_fcntl", path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class FilenoTests(unittest.TestCase):
    def test_integer_fd_is_returned_unchanged(self):
        shim = _load_shim()
        self.assertEqual(shim._fileno(7), 7)
        self.assertEqual(shim._fileno(0), 0)

    def test_file_object_uses_fileno(self):
        shim = _load_shim()
        with tempfile.TemporaryFile() as handle:
            self.assertEqual(shim._fileno(handle), handle.fileno())
            # This is the JoinMarket call shape that used to raise
            # TypeError: '_io.BufferedRandom' object cannot be interpreted
            # as an integer, because _handle passed the file object straight
            # to msvcrt.get_osfhandle.
            self.assertIsInstance(shim._fileno(handle), int)


if __name__ == "__main__":
    unittest.main()
