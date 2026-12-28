#!/usr/bin/env python3
"""Static regression checks for the Windows supply-chain gates.

PowerShell/NSIS cannot execute on the Linux dev box, so these tests pin
the fail-closed properties of the scripts as text: if a future edit
reintroduces an optional SHA256SUMS, an unpinned pip install, a
whole-tree installer copy, a silent wallet deletion, or a clearnet
WebView2 download path, a test fails here first. They complement, and
do not replace, the Windows runtime verification in
docs/WINDOWS_INSTALLER.md.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ROOT / "scripts"


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class AssembleGateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = _read(SCRIPTS / "assemble-jmwalletd-runtime.ps1")

    def test_sums_and_pin_are_mandatory(self):
        self.assertIn("Stage SHA256SUMS is mandatory", self.text)
        self.assertIn("assemble-inputs.sha256", self.text)
        self.assertNotIn("Optional integrity check", self.text)
        self.assertNotRegex(self.text, r"if \(Test-Path \$sumsFile\)")

    def test_no_unpinned_pip_installs(self):
        installs = [
            line
            for line in self.text.splitlines()
            if "-m pip install" in line
        ]
        self.assertGreaterEqual(len(installs), 3)
        # Every install command block must carry --require-hashes, except
        # the local-source JoinMarket installs which are pinned by the
        # verified source zip and must use --no-deps --no-build-isolation.
        blocks = re.split(r"(?=& \$python -m pip install)", self.text)
        for block in blocks:
            if "-m pip install" not in block:
                continue
            head = block[:600]
            self.assertTrue(
                "--require-hashes" in head
                or ("--no-deps" in head and "--no-build-isolation" in head),
                head,
            )
        self.assertNotIn("win32-setctime importlib-metadata", self.text)

    def test_get_pip_verified_before_execution(self):
        verify = self.text.index("Verified $($pinned.Count) pinned stage inputs")
        execute = self.text.index("& $python $getPip")
        self.assertLess(verify, execute)

    def test_zip_slip_and_sdist_guards(self):
        self.assertIn("Assert-ZipEntriesSafe", self.text)
        self.assertIn("Non-wheel file in wheels", self.text)


class StageGateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = _read(SCRIPTS / "stage-windows-installer-runtime.ps1")

    def test_stale_payload_purged_and_skipjm_safe(self):
        self.assertIn("Removing stale payload", self.text)
        self.assertIn("still staged despite -SkipJm", self.text)

    def test_allowlist_and_data_refusal(self):
        self.assertIn("$allowedTop", self.text)
        self.assertIn("JM runtime data\\ is not empty", self.text)
        self.assertNotRegex(self.text, r"Copy-Tree \$JmRuntimeDir")
        self.assertIn("PAYLOAD-MANIFEST.sha256", self.text)

    def test_build_gates(self):
        self.assertIn("offlineInstaller", self.text)
        self.assertIn("still targets MSI", self.text)
        self.assertIn("cargo tauri build -- --locked", self.text)


class InstallerHookTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = _read(
            ROOT / "apps/windows-gui/src-tauri/windows/installer-hooks.nsh"
        )

    def test_uninstall_hooks_exist(self):
        self.assertIn("NSIS_HOOK_PREUNINSTALL", self.text)
        self.assertIn("NSIS_HOOK_POSTUNINSTALL", self.text)
        self.assertIn("NSIS_HOOK_PREINSTALL", self.text)
        self.assertIn("NSIS_HOOK_POSTINSTALL", self.text)

    def test_wallet_deletion_is_opt_in_only(self):
        # Default-No prompt, explicit silent switch, and a keep-path
        # message; no unconditional recursive delete of data.
        self.assertIn("MB_DEFBUTTON2", self.text)
        self.assertIn("/DELETEWALLETDATA", self.text)
        self.assertIn("never silently", self.text.lower())
        for match in re.finditer(r'RMDir /r "\$INSTDIR\\data"', self.text):
            context = self.text[max(0, match.start() - 2000):match.start()]
            self.assertIn("VelumDeleteData", context)

    def test_process_stop_is_install_dir_scoped(self):
        self.assertIn("VELUM_INSTDIR", self.text)
        self.assertIn("StartsWith", self.text)


class ToolchainAndConfigTests(unittest.TestCase):
    def test_toolchain_pinned(self):
        text = _read(ROOT / "rust-toolchain.toml")
        self.assertRegex(text, r'channel\s*=\s*"\d+\.\d+\.\d+"')
        self.assertNotRegex(text, r'channel\s*=\s*"(stable|beta|nightly)"')

    def test_config_example_not_signet_http(self):
        text = _read(ROOT / "config/examples/joinmarket-ng.neutrino.toml")
        self.assertNotRegex(text, r'network\s*=\s*"signet"')
        self.assertNotRegex(text, r'neutrino_url\s*=\s*"http://')
        self.assertIn("NEUTRINO_NO_AUTH", text)  # as a warning

    def test_readme_does_not_claim_verified_runtimes(self):
        text = _read(ROOT / "README.md")
        self.assertNotIn("download verified runtimes", text)


if __name__ == "__main__":
    unittest.main(verbosity=2)
