#!/usr/bin/env python3
"""Call JoinMarket NG's official initialize_commitment_history.

This script never writes commitments.json itself and never overwrites an
existing file or symlink. If the history already exists, it exits 0 and
leaves the file untouched.

It is the same operator step as ``jm-taker init-commitment-history`` after
the CLI confirmation prompt: ``taker.podle_manager.initialize_commitment_history``
(which calls ``jmcore.paths.create_commitment_history`` with
``generated_wallets_only=False``).

Do not use this for a previously used wallet. Restore trusted history
instead. Empty initialization is only for a new, unused data directory.

The data directory must already exist and neither it nor its ``cmtdata``
child may be a symlink: following a planted link would initialize (and
later trust) history in a directory the operator did not choose. Run it
with the portable runtime interpreter and ``-P``/``PYTHONSAFEPATH=1`` so
a stray ``taker``/``jmcore`` package in the working directory cannot be
imported instead of the runtime's.
"""

from __future__ import annotations

import argparse
import os
import sys
from pathlib import Path


def _scrub(text: object) -> str:
    """Strip filesystem paths from error text ().

    Errors go to stderr/logs that may be shared for support; a full
    data-dir path leaks the account name and install layout. Keep the
    message shape, drop anything path-like.
    """
    import re

    s = str(text)
    s = re.sub(r"[A-Za-z]:\\[^\s'\"]+", "<path>", s)
    s = re.sub(r"(?<![\w.])/(?:[^\s/'\"]+/)+[^\s/'\"]*", "<path>", s)
    return s


def _lexists(path: Path) -> bool:
    return os.path.lexists(path)


def _validate_data_dir(data_dir: Path) -> Path | None:
    """Return the resolved data dir, or None (after printing) if unsafe."""
    if data_dir.is_symlink():
        print("Refusing symlinked --data-dir.", file=sys.stderr)
        return None
    if not data_dir.is_dir():
        print("--data-dir must be an existing directory.", file=sys.stderr)
        return None
    resolved = data_dir.resolve()
    if resolved.parent == resolved:
        print("Refusing filesystem root as --data-dir.", file=sys.stderr)
        return None
    cmtdata = resolved / "cmtdata"
    if cmtdata.is_symlink():
        print("Refusing symlinked cmtdata directory.", file=sys.stderr)
        return None
    if _lexists(cmtdata) and not cmtdata.is_dir():
        print("cmtdata exists and is not a directory.", file=sys.stderr)
        return None
    return resolved


def _drop_unsafe_sys_path() -> None:
    # Defense in depth alongside -P/PYTHONSAFEPATH: never import taker or
    # jmcore from the current working directory or an empty path entry.
    cwd = os.getcwd()
    sys.path = [
        entry
        for entry in sys.path
        if entry not in ("", ".") and os.path.abspath(entry) != cwd
    ]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Initialize a missing, empty JoinMarket commitment history."
    )
    parser.add_argument(
        "--data-dir",
        "-d",
        required=True,
        type=Path,
        help="JoinMarket data directory (the daemon --data-dir)",
    )
    args = parser.parse_args(argv)
    validated = _validate_data_dir(args.data_dir)
    if validated is None:
        return 2
    data_dir = validated
    history = data_dir / "cmtdata" / "commitments.json"
    if _lexists(history):
        print("commitments.json already exists; it was not changed.")
        return 0
    _drop_unsafe_sys_path()

    try:
        from taker.podle_manager import (  # type: ignore
            CommitmentHistoryError,
            initialize_commitment_history,
        )
    except ImportError as exc:
        # Fail closed (): the jmcore fallback used to call
        # create_commitment_history(path) with its default
        # generated_wallets_only semantics, silently different from
        # taker.podle_manager.initialize_commitment_history
        # (generated_wallets_only=False). If the primary import
        # disappears in JoinMarket NG 0.45.0, that is an API change to
        # recheck deliberately (docs/REPIN_0.45.0.md), not to paper
        # over with different commitment-history semantics.
        print(
            "Could not import JoinMarket's "
            "taker.podle_manager.initialize_commitment_history. Run this "
            "with the portable jmwalletd runtime Python; if the import "
            "moved in a new JoinMarket version, recheck the "
            "generated_wallets_only=False semantics before adapting.",
            file=sys.stderr,
        )
        print(f"Import error: {_scrub(exc)}", file=sys.stderr)
        return 2

    try:
        initialize_commitment_history(data_dir)
    except CommitmentHistoryError as exc:
        print(_scrub(exc), file=sys.stderr)
        return 1
    except OSError as exc:
        print(f"Could not initialize commitment history: {_scrub(exc)}", file=sys.stderr)
        return 1
    except RuntimeError as exc:
        print(_scrub(exc), file=sys.stderr)
        return 1

    print("Initialized commitment history.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
