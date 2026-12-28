#!/usr/bin/env python3
"""Offline test for patch-orderbook-watcher-windows.py."""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

PATCH = Path(__file__).with_name("patch-orderbook-watcher-windows.py")

SAMPLE = (
    '"""sample"""\n'
    "import signal\n"
    "import asyncio\n\n"
    "async def run_watcher():\n"
    "    loop = asyncio.get_running_loop()\n"
    "    shutdown_event = asyncio.Event()\n"
    "    def shutdown_handler() -> None:\n"
    "        shutdown_event.set()\n"
    "    for sig in (signal.SIGTERM, signal.SIGINT):\n"
    "        loop.add_signal_handler(sig, shutdown_handler)\n"
    "    await shutdown_event.wait()\n"
)


def main() -> int:
    with tempfile.TemporaryDirectory() as td:
        target = Path(td) / "main.py"
        target.write_text(SAMPLE, encoding="utf-8")
        r1 = subprocess.run([sys.executable, str(PATCH), str(target)], check=False)
        assert r1.returncode == 0, r1.returncode
        text = target.read_text(encoding="utf-8")
        assert "Privacy Wallet Windows patch" in text
        assert "NotImplementedError" in text
        r2 = subprocess.run([sys.executable, str(PATCH), str(target)], check=False)
        assert r2.returncode == 0
        assert text.count("Privacy Wallet Windows patch") == 1
    print("ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
