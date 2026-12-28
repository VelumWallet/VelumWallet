#!/usr/bin/env python3
"""Patch bundled jmwalletd/wallet_ops.py for all-network first-run creation height.

Fixes two Neutrino rescan bugs across mainnet, signet, testnet, and regtest:
1. create_wallet() recorded creation_height but called ws.sync() without
   calling backend.set_wallet_creation_height(creation_height), causing
   NeutrinoBackend to fall back to the 105,120-block (~2 year) lookback
   and rescan 1,000 empty brand-new addresses over Tor.
2. _recover_reserved_wallet() did not clear backend.set_wallet_creation_height(None),
   risking a stale creation_height hint from a previously opened wallet.
"""

from __future__ import annotations

import argparse
import py_compile
import sys
from pathlib import Path

CREATE_ANCHOR = """        except Exception as exc:
            logger.warning(f"Could not fetch block height for wallet birthday: {exc}")

        wallet_settings = _get_wallet_settings()"""

CREATE_PATCHED = """        except Exception as exc:
            logger.warning(f"Could not fetch block height for wallet birthday: {exc}")

        # Propagate the recorded creation height to the backend BEFORE the
        # initial sync() so brand-new wallets on every network (mainnet,
        # signet, testnet, regtest) scan from creation_height instead of
        # falling back to the 105,120-block (~2 year) lookback window.
        if creation_height is not None and creation_height > 0:
            backend.set_wallet_creation_height(creation_height)

        wallet_settings = _get_wallet_settings()"""

RECOVER_ANCHOR = """    backend = await get_backend(
        data_dir=data_dir,
        mnemonic=seedphrase,
        network=_get_network(),
        passphrase=bip39_passphrase,
    )

    wallet_settings = _get_wallet_settings()"""

RECOVER_PATCHED = """    backend = await get_backend(
        data_dir=data_dir,
        mnemonic=seedphrase,
        network=_get_network(),
        passphrase=bip39_passphrase,
    )

    # Clear any stale creation height hint from a previously opened wallet
    # so recovered wallets scan full history on every network.
    backend.set_wallet_creation_height(None)

    wallet_settings = _get_wallet_settings()"""

CREATE_MARKER = "backend.set_wallet_creation_height(creation_height)"
RECOVER_MARKER = "backend.set_wallet_creation_height(None)"


def check_text(text: str) -> tuple[bool, bool]:
    has_create = CREATE_MARKER in text and "if creation_height is not None and creation_height > 0:" in text
    has_recover = RECOVER_MARKER in text
    return has_create, has_recover


def patch_file(target: Path, check_only: bool) -> int:
    # Error messages never echo full paths (support-log hygiene).
    if target.is_symlink() or not target.is_file():
        print("ERROR: target is missing or a symlink; refusing.", file=sys.stderr)
        return 1
    if target.name != "wallet_ops.py":
        print("ERROR: target must be wallet_ops.py; refusing.", file=sys.stderr)
        return 1

    raw = target.read_bytes()
    eol = "\r\n" if b"\r\n" in raw else "\n"
    text = raw.decode("utf-8").replace("\r\n", "\n")

    has_create, has_recover = check_text(text)
    if check_only:
        if has_create and has_recover:
            try:
                py_compile.compile(str(target), doraise=True)
            except py_compile.PyCompileError:
                print("ERROR: wallet_ops.py does not compile.", file=sys.stderr)
                return 1
            print("OK: wallet_ops.py already has create_wallet and recover_wallet creation_height patches")
            return 0
        print(f"MISSING PATCH in wallet_ops.py: create={has_create}, recover={has_recover}", file=sys.stderr)
        return 1

    changed = False
    if not has_create:
        if text.count(CREATE_ANCHOR) != 1:
            print("ERROR: create_wallet anchor is missing or ambiguous in wallet_ops.py; upstream changed, recheck before patching (docs/REPIN_0.45.0.md).", file=sys.stderr)
            return 1
        text = text.replace(CREATE_ANCHOR, CREATE_PATCHED, 1)
        changed = True

    if not has_recover:
        if text.count(RECOVER_ANCHOR) != 1:
            print("ERROR: _recover_reserved_wallet anchor is missing or ambiguous in wallet_ops.py; upstream changed, recheck before patching (docs/REPIN_0.45.0.md).", file=sys.stderr)
            return 1
        text = text.replace(RECOVER_ANCHOR, RECOVER_PATCHED, 1)
        changed = True

    if changed:
        out_bytes = text.replace("\n", eol).encode("utf-8")
        # Atomic same-directory replace; never write through a link
        # (symlink target already refused above).
        import os
        import tempfile

        fd, tmp_name = tempfile.mkstemp(
            dir=str(target.parent), prefix=".wallet_ops.", suffix=".tmp"
        )
        try:
            with os.fdopen(fd, "wb") as fh:
                fh.write(out_bytes)
            os.replace(tmp_name, target)
        except BaseException:
            try:
                os.unlink(tmp_name)
            except OSError:
                pass
            raise

    # Remove stale bytecode so Python recompiles the patched source cleanly.
    pycache = target.parent / "__pycache__"
    if pycache.is_dir():
        for pyc in pycache.glob(f"{target.stem}.*.pyc"):
            pyc.unlink(missing_ok=True)

    try:
        py_compile.compile(str(target), doraise=True)
    except py_compile.PyCompileError:
        print("ERROR: patched wallet_ops.py does not compile.", file=sys.stderr)
        return 1
    ok_create, ok_recover = check_text(target.read_text(encoding="utf-8").replace("\r\n", "\n"))
    if not (ok_create and ok_recover):
        print("ERROR: post-patch verification failed for wallet_ops.py", file=sys.stderr)
        return 1

    status = "PATCHED" if changed else "ALREADY_PATCHED"
    print(f"{status}: wallet_ops.py")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Patch jmwalletd/wallet_ops.py creation_height handling")
    parser.add_argument("--check", action="store_true", help="Verify patch is present without modifying")
    parser.add_argument("target", type=Path, help="Path to jmwalletd/wallet_ops.py")
    args = parser.parse_args()
    return patch_file(args.target, check_only=args.check)


if __name__ == "__main__":
    raise SystemExit(main())
