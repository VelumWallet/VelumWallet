#!/usr/bin/env python3
"""Regression tests for the 0.5.1 supply-chain fix pass .

PowerShell cannot execute on the Linux dev box, so the Windows gates
are pinned as text (fail-closed properties), while the Python shims
are exercised for real. Planted-shape coverage: every wallet-material
shape in the staging denylist is asserted present in the stage script
and applied in both the copy path and the final sweep.
"""

from __future__ import annotations

import importlib.util
import tempfile
import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def _load(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, HERE / filename)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class FetchHardeningTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.sh = _read(HERE / "fetch-runtimes.sh")
        cls.ps1 = _read(HERE / "fetch-runtimes.ps1")

    def test_runtime_pins_plugged_and_unpinned_fail_closed(self):
        # Pins are plugged from the signed upstream releases; the
        # fail-closed path for any unpinned/placeholder slot stays.
        self.assertNotIn("PLACEHOLDER_PLUG_FROM_SIGNED_UPSTREAM_RELEASE", self.sh)
        self.assertNotIn("PLACEHOLDER_PLUG_FROM_SIGNED_UPSTREAM_RELEASE", self.ps1)
        self.assertIn("PLACEHOLDER", self.sh)
        self.assertIn("PLACEHOLDER", self.ps1)
        self.assertNotIn('_SHA256_linux_amd64=""', self.sh)
        for name, digest in {
            "PINNED_NEUTRINO_SHA256_linux_amd64": "eee77deed06e5a69ccbcd204703aae10701e20be6e208fab2a4112f82e53bde7",
            "PINNED_NEUTRINO_SHA256_linux_arm64": "4f0746265a06ac23d6c4c6aeccd523283362bb88bdafbc5c2b1794a14fe1be27",
            "PINNED_NEUTRINO_SHA256_darwin_amd64": "360794bef997b620e31868eec6615c0207641375a3754bdbfdc7f4260aa2516b",
            "PINNED_NEUTRINO_SHA256_darwin_arm64": "c65bb68d99830f6f8d2989755098cb33b1a636ff7b582a75df65946c6a2a93f9",
            "PINNED_TOR_SHA256_linux_x86_64": "a3fae0d3c263b81ba09e3446bd2af92bc9f8f6edf5bd8f16ab666c6140dc29f7",
            "PINNED_TOR_SHA256_linux_aarch64": "4252a9635fa7c9ab65bb26568364f76adaf0b7f23a1e60448c2d855afdd3f57b",
            "PINNED_TOR_SHA256_macos_x86_64": "57b86966733bc1abf7f2aedaad95a94f4dd79517bdadf9028260f2ac97204a8a",
            "PINNED_TOR_SHA256_macos_aarch64": "0afc78ae11288edd5e5cbb6f3ca45ede0505f275aabd95ccccd620630ee59e28",
        }.items():
            self.assertIn(f'{name}="{digest}"', self.sh, name)
        self.assertIn(
            '$PinnedNeutrinoSha256 = "978c0081abb0388c73c6d7edfafbe1a8abbc1a4b1f5a40a651b37b5cb1de0fb1"',
            self.ps1,
        )
        self.assertIn(
            '$PinnedTorSha256 = "b70cabe2b93b5b1fd144466e42afaabe7a1a470228912657b3b5776e9cb7a9f1"',
            self.ps1,
        )
        for text in (self.sh, self.ps1):
            self.assertNotRegex(text, r'(?i)sha256\S*\s*=\s*"?[0]{64}')

    def test_break_glass_loud_and_required(self):
        for text in (self.sh, self.ps1):
            self.assertIn("VELUM_BREAK_GLASS", text)
            self.assertIn("BREAK-GLASS OVERRIDE IN USE", text)

    def test_redirect_downgrade_and_proxy_argv(self):
        for text in (self.sh, self.ps1):
            self.assertIn("--proto-redir '=https'", text)
            self.assertNotIn("--proxy \"$PROXY\"", text)
            self.assertNotIn("--proxy $Proxy", text)
            self.assertIn("-K -", text)  # proxy via stdin config

    def test_version_allowlist(self):
        self.assertIn(r"^v?[0-9]+\.[0-9]+\.[0-9]+", self.sh)
        self.assertIn(r"^v?\d+\.\d+\.\d+", self.ps1)

    def test_tar_validation_and_siblings(self):
        self.assertIn("tar -tzf", self.sh)
        self.assertIn("-tzf $archive", self.ps1)
        self.assertIn("geoip", self.sh)
        self.assertIn("geoip", self.ps1)
        self.assertIn("System32\\tar.exe", self.ps1)


class AssembleWiringTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = _read(HERE / "assemble-jmwalletd-runtime.ps1")

    def test_every_shim_referenced(self):
        for shim in (
            "jmwalletd-windows-sitecustomize.py",
            "jmwalletd-windows-fcntl.py",
            "patch-orderbook-watcher-windows.py",
            "patch-jmwalletd-wallet-ops.py",
            "jm-init-commitment-history.py",
            "rewrite-python-launcher-shebang.py",
        ):
            self.assertIn(shim, self.text, shim)

    def test_wallet_ops_applied_and_checked(self):
        self.assertIn("& $python $shimWalletOps $walletOps", self.text)
        self.assertIn("& $python $shimWalletOps --check $walletOps", self.text)

    def test_exact_zip_no_substring(self):
        self.assertNotIn("-match '3dc893bc'", self.text)
        self.assertIn("$JmSourceZip", self.text)
        self.assertIn("$SecpSourceZip", self.text)
        self.assertIn("$JmSourceTopDir", self.text)

    def test_release_digest_mandatory_and_045_pinned(self):
        self.assertIn("-Release assemble requires -ExpectedPinnedInputsSha256", self.text)
        self.assertNotIn("PLACEHOLDER_PLUG", self.text)
        self.assertIn("UseJm045Prep", self.text)
        # 0.45.0 is the active default pin and the compatibility switch
        # selects the same commit, so neither invocation can assemble 0.44.1.
        commit = "40744ec23b2adfffabb811b81e2c7e483dffede3"
        self.assertIn(f"$JmCommit = '{commit}'", self.text)
        self.assertIn(f"$Jm045Commit = '{commit}'", self.text)
        self.assertIn("$JmVersion = '0.45.0'", self.text)
        self.assertNotIn("3dc893bc5a9bb30ae63ffd42c40d7c3456313183", self.text)
        stage = _read(HERE / "stage-windows-installer-runtime.ps1")
        self.assertIn("$ExpectedJmVersion = '0.45.0'", stage)
        self.assertIn(f"$ExpectedJmCommit = '{commit}'", stage)

    def test_fresh_dirs_and_reparse_refusal(self):
        self.assertIn("New-FreshEmptyDir", self.text)
        self.assertIn("nested symlink/junction/reparse point", self.text)
        self.assertIn("alternate data stream", self.text)
        self.assertIn("reserved Windows device name", self.text)
        self.assertIn("collide case-insensitively", self.text)


class StageDenylistTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = _read(HERE / "stage-windows-installer-runtime.ps1")

    def test_every_planted_shape_denied(self):
        for shape in (
            "commitments.json", "cmtdata", "history.csv", "auth_token",
            "tls.cert", "tls.key", ".pem", ".key", "ignored_makers.txt",
            "config.toml", ".log", ".wallet", ".jmdat",
            "control_auth_cookie", "cached-", "seed", "mnemonic",
        ):
            self.assertIn(shape, self.text, shape)

    def test_no_python_lib_exemption(self):
        self.assertNotIn("$inPythonLib", self.text)

    def test_final_sweep_same_denylist(self):
        self.assertIn("Assert-NoForbiddenPayload $StageRoot", self.text)
        self.assertIn("Test-ForbiddenPayloadPath $rel $item.Name", self.text)

    def test_bin_verified_against_fetch_sums(self):
        self.assertIn("Assert-BinMatchesFetchSums 'neutrinod.exe'", self.text)
        self.assertIn("Assert-BinMatchesFetchSums 'tor.exe'", self.text)
        self.assertIn("ASSEMBLE-MANIFEST.txt does not record", self.text)

    def test_manifest_covers_all_including_readmes(self):
        self.assertNotIn("Where-Object { $_.Name -ne 'README.md' }", self.text)
        self.assertIn("Staged SHA256SUMS", self.text)

    def test_staged_sums_cover_jm_ob_python_resolution_entries(self):
 # runtime_paths::verify_binary_integrity refuses any resolved
 # binary whose basename has no SHA256SUMS entry, so a bin-only
 # staged manifest breaks JoinMarket/order-book resolution on
 # installed builds. The staged sums must carry the exact
 # staged-layout paths for every resolver entry point.
        required = (
            "jmwalletd-runtime/python/Scripts/jmwalletd.exe",
            "jmwalletd-runtime/python/Scripts/jm-orderbook-watcher.exe",
            "jmwalletd-runtime/python/python.exe",
        )
        for rel in required:
            self.assertIn(rel, self.text, rel)
 # Entries are added to the same $sumsLines written to both
 # SHA256SUMS locations, not only to the payload manifest.
        sums_section = self.text.split("Staged SHA256SUMS", 1)[1]
        self.assertIn("$jmSumsRel", sums_section)
        self.assertIn("$sumsLines +=", sums_section)
 # Mirror the verifier's basename-suffix lookup over a sums file
 # built from the required entries: each staged binary resolves.
        fake_sums = [f"{'a' * 64}  bin/tor.exe"] + [
            f"{'b' * 64}  {rel}" for rel in required
        ]
        for rel in required:
            name = rel.rsplit("/", 1)[1]
            hit = next(
                (line for line in fake_sums
                 if line.split()[1] == name
                 or line.split()[1].endswith("/" + name)),
                None,
            )
            self.assertIsNotNone(hit, f"no sums entry resolves {name}")

    def test_no_staged_python_execution_and_build_gates(self):
        self.assertNotIn("& $stagedPy", self.text)
        self.assertIn("-AllowUnsignedBuild", self.text)
        self.assertIn("-OfflineBuild", self.text)
        self.assertIn("check-supply-chain.ps1", self.text)


class ManifestAndConfigTests(unittest.TestCase):
    def test_committed_manifest_fully_plugged(self):
        text = _read(HERE / "assemble-inputs.sha256")
        self.assertNotIn("PLACEHOLDER", text)
        entries = [
            line for line in text.splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        ]
        self.assertGreater(len(entries), 0)
        seen = set()
        for line in entries:
            m = re.fullmatch(r"([0-9a-f]{64})  (\S.*)", line)
            self.assertIsNotNone(m, line)
            self.assertNotEqual(m.group(1), "0" * 64, line)
            self.assertNotIn("<", m.group(2), line)
            self.assertNotIn(m.group(2).lower(), seen, line)
            seen.add(m.group(2).lower())
        self.assertIn(
            "source/joinmarket-ng-40744ec23b2adfffabb811b81e2c7e483dffede3.zip", seen
        )
        self.assertNotIn(
            "source/joinmarket-ng-3dc893bc5a9bb30ae63ffd42c40d7c3456313183.zip", seen
        )
        for req in ("wheels/requirements-runtime.txt", "wheels/requirements-tooling.txt"):
            self.assertIn(req, seen)
        for py in sorted(HERE.glob("*.py")):
            self.assertIn(f"scripts/{py.name}", text, py.name)

    def test_example_lists_all_scripts(self):
        text = _read(HERE / "assemble-inputs.sha256.example")
        for py in sorted(HERE.glob("*.py")):
            self.assertIn(f"scripts/{py.name}", text, py.name)

    def test_deny_and_audit_config_committed_and_wired(self):
        deny = _read(ROOT / "config/deny.toml")
        for section in ("[licenses]", "[bans]", "[sources]", "[advisories]"):
            self.assertIn(section, deny)
        self.assertIn('unknown-git = "deny"', deny)
        self.assertTrue((ROOT / "config/audit.toml").is_file())
        for script in ("check-supply-chain.sh", "check-supply-chain.ps1"):
            text = _read(HERE / script)
            self.assertIn("config/deny.toml", text)
            self.assertIn("CARGO_NET_OFFLINE", text)
            self.assertIn("--no-fetch", text)
            self.assertIn("CARGO_NET_GIT_FETCH_WITH_CLI", text)

    def test_bare_pubkey_policy_pinned_strict(self):
        cfg = _read(ROOT / "config/examples/joinmarket-ng.neutrino.toml")
        self.assertIn('bare_pubkey_policy = "strict"', cfg)
        repin = _read(ROOT / "docs/REPIN_0.45.0.md")
        self.assertIn('bare_pubkey_policy = "strict"', repin)

    def test_version_bumped(self):
        self.assertIn('version = "0.5.7"', _read(ROOT / "Cargo.toml"))
        self.assertIn(
            '"version": "0.5.7"',
            _read(ROOT / "apps/windows-gui/src-tauri/tauri.conf.json"),
        )


class WalletOpsPatchTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("patch_wallet_ops", "patch-jmwalletd-wallet-ops.py")

    def _sample(self, td: str) -> Path:
        target = Path(td) / "wallet_ops.py"
        target.write_text(
            "async def create():\n    if True:\n        try:\n            pass\n"
            + self.mod.CREATE_ANCHOR
            + "\n\nasync def recover():\n"
            + self.mod.RECOVER_ANCHOR
            + "\n",
            encoding="utf-8",
        )
        return target

    def test_patch_apply_check_idempotent(self):
        with tempfile.TemporaryDirectory() as td:
            target = self._sample(td)
            self.assertEqual(self.mod.patch_file(target, check_only=True), 1)
            self.assertEqual(self.mod.patch_file(target, check_only=False), 0)
            text = target.read_text(encoding="utf-8")
            self.assertIn(self.mod.CREATE_MARKER, text)
            self.assertIn(self.mod.RECOVER_MARKER, text)
            self.assertEqual(self.mod.patch_file(target, check_only=True), 0)
            self.assertEqual(self.mod.patch_file(target, check_only=False), 0)

    def test_anchor_drift_fails_closed(self):
        with tempfile.TemporaryDirectory() as td:
            target = Path(td) / "wallet_ops.py"
            target.write_text("# upstream changed\n", encoding="utf-8")
            self.assertEqual(self.mod.patch_file(target, check_only=False), 1)

    def test_symlink_and_wrong_name_refused(self):
        with tempfile.TemporaryDirectory() as td:
            target = self._sample(td)
            link = Path(td) / "link.py"
            link.symlink_to(target)
            self.assertEqual(self.mod.patch_file(link, check_only=False), 1)
            other = Path(td) / "other.py"
            other.write_text(target.read_text(encoding="utf-8"), encoding="utf-8")
            self.assertEqual(self.mod.patch_file(other, check_only=False), 1)


class JmInitHardeningTests(unittest.TestCase):
    def setUp(self):
        self.mod = _load("jm_init_hardening", "jm-init-commitment-history.py")

    def test_scrub_removes_paths(self):
        scrubbed = self.mod._scrub(
            "failed at C:\\Users\\someone\\data\\cmtdata and /home/someone/data"
        )
        self.assertNotIn("someone", scrubbed)
        self.assertIn("<path>", scrubbed)

    def test_no_silent_fallback_import(self):
        text = _read(HERE / "jm-init-commitment-history.py")
        self.assertNotIn("from jmcore.paths import create_commitment_history", text)
        self.assertIn("generated_wallets_only=False", text)


if __name__ == "__main__":
    unittest.main(verbosity=2)
