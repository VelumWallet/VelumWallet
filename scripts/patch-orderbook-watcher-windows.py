#!/usr/bin/env python3
"""Patch JoinMarket NG orderbook_watcher for Windows ProactorEventLoop.

asyncio.loop.add_signal_handler is not supported on Windows. Without this
patch, `jm-orderbook-watcher` raises NotImplementedError during startup.
Idempotent: safe to re-run on an already-patched tree.

Usage (offline, on the Windows assemble machine):

  python patch-orderbook-watcher-windows.py path/to/site-packages/orderbook_watcher/main.py
"""

from __future__ import annotations

import os
import stat
import sys
import tempfile
from pathlib import Path

MAX_SOURCE_BYTES = 1 << 20  # orderbook_watcher/main.py is a few KiB

OLD = """    for sig in (signal.SIGTERM, signal.SIGINT):
        loop.add_signal_handler(sig, shutdown_handler)
"""

NEW = """    # Privacy Wallet Windows patch: ProactorEventLoop has no add_signal_handler.
    try:
        for sig in (signal.SIGTERM, signal.SIGINT):
            loop.add_signal_handler(sig, shutdown_handler)
    except (NotImplementedError, RuntimeError, AttributeError):
        for sig in (getattr(signal, "SIGTERM", None), signal.SIGINT):
            if sig is None:
                continue
            try:
                signal.signal(sig, lambda *_args: shutdown_handler())
            except (ValueError, OSError, RuntimeError):
                pass
"""

MARKER = "Privacy Wallet Windows patch"


def patch_file(path: Path) -> int:
    # Never follow a symlink: the assemble step must patch the exact file
    # pip installed, not wherever a planted link points.
    if path.is_symlink() or not path.is_file():
        print(f"ERROR: target is not a regular file: {path}", file=sys.stderr)
        return 2
    if path.suffix != ".py":
        print(f"ERROR: target must be a .py file: {path}", file=sys.stderr)
        return 2
    if path.stat().st_size > MAX_SOURCE_BYTES:
        print(f"ERROR: target is unexpectedly large: {path}", file=sys.stderr)
        return 2
    text = path.read_text(encoding="utf-8")
    if MARKER in text:
        if OLD in text:
            print(
                f"ERROR: {path} contains both the patch marker and the "
                "unpatched block; refusing to guess its state",
                file=sys.stderr,
            )
            return 2
        print(f"already patched: {path}")
        return 0
    count = text.count(OLD)
    if count != 1:
        print(
            f"ERROR: expected exactly one signal-handler block in {path}, "
            f"found {count}",
            file=sys.stderr,
        )
        return 2
    patched = text.replace(OLD, NEW, 1)
    # Atomic in-place replace, preserving the installed file mode, so a
    # crash mid-write cannot leave a truncated daemon entry point.
    mode = stat.S_IMODE(path.stat().st_mode)
    fd, tmp_name = tempfile.mkstemp(
        dir=str(path.parent), prefix=path.name + ".", suffix=".tmp"
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(patched)
        os.chmod(tmp_name, mode)
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise
    print(f"patched: {path}")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    return patch_file(Path(argv[1]))


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
