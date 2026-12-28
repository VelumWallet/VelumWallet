#!/usr/bin/env python3
"""Rewrite or check Windows setuptools console-script launcher shebangs.

pip/setuptools Windows entry-point launchers (Scripts\\*.exe) embed an absolute
shebang such as ``#!C:\\src\\jmwalletd-runtime\\python\\python.exe``. That path
exists on the assemble machine but not on a clean OOB install under
``%LOCALAPPDATA%\\Privacy Wallet\\runtime\\...``, so the launcher exits with
"Failed to open executable".

Portable Scripts must not hardcode C:\\src\\... (or any absolute drive path).
This tool rewrites the shebang in-place to a relative form ``#!..\\python.exe``
(padded with spaces to preserve PE layout) or fails a --check if an absolute
shebang remains.

Usage:
  rewrite-python-launcher-shebang.py --rewrite path\\to\\jmwalletd.exe
  rewrite-python-launcher-shebang.py --check path\\to\\jmwalletd.exe [...]
"""

from __future__ import annotations

import argparse
import os
import re
import stat
import struct
import sys
import tempfile
from pathlib import Path

MAX_LAUNCHER_BYTES = 64 << 20  # distlib launchers are ~100 KiB

# Relative to Scripts\\*.exe → sibling ..\\python.exe
RELATIVE_SHEBANG = b"#!..\\python.exe"

# Absolute shebang: drive path (#!C:\...), UNC (#!\\server\...),
# POSIX absolute (#!/...), or home-relative (#!~/...). None of these is
# portable to a clean install; only RELATIVE_SHEBANG is.
ABS_SHEBANG_RE = re.compile(rb"#![ \t]*(?:[A-Za-z]:[\\/]|\\\\|/|~/)")
# Explicit assemble-machine path that must never ship
DEV_RUNTIME_MARKER = b"C:\\src\\jmwalletd-runtime"

# Zip record signatures (launcher = PE stub + shebang + appended zip)
ZIP_LFH_SIG = b"PK\x03\x04"
ZIP_CDH_SIG = b"PK\x01\x02"
EOCD_SIG = b"PK\x05\x06"

# A shebang interpreter line: "#!", optional blanks, then printable ASCII
# (spaces allowed inside, e.g. padding), terminated by LF / CR / NUL.
# Requiring a printable char after "#!" skips UTF-16 junk like "#!\0\0PATHEXT".
_SHEBANG_LINE_RE = re.compile(rb"#![ \t]*[!-~][!-~ ]*(?=[\r\n\x00])")


def _appended_zip_start(data: bytes) -> int | None:
    """Return the file offset where a zip archive appended to the PE begins.

    distlib/setuptools Windows launchers are ``launcher.exe + shebang + zip``
    where the zip holds ``__main__.py``. The end-of-central-directory record
    stores the central-directory offset relative to the start of the zip, so
    ``eocd - cd_size - cd_offset`` yields the zip start in the file.
    """
    eocd = data.rfind(EOCD_SIG, max(0, len(data) - (22 + 65535)))
    if eocd < 0 or eocd + 22 > len(data):
        return None
    _disk, _cd_disk, _n_disk, _n_total, cd_size, cd_off, comment_len = struct.unpack_from(
        "<HHHHIIH", data, eocd + 4
    )
    if eocd + 22 + comment_len != len(data):
        return None  # trailing bytes: not a zip-terminated launcher
    zip_start = eocd - cd_size - cd_off
    if zip_start < 2 or zip_start >= eocd:
        return None
    if data[zip_start : zip_start + 4] not in (ZIP_LFH_SIG, ZIP_CDH_SIG):
        return None
    return zip_start


def _shebang_candidates(data: bytes) -> list[tuple[int, int]]:
    r"""All plausible ``#!`` interpreter lines in the whole file as [start, end).

    The span excludes the line terminator (LF, CR, or NUL). A bare ``#!``
    followed by NUL (UTF-16 resource strings such as ``#!\0PATHEXT`` inside the
    distlib stub) is not a candidate.
    """
    return [(m.start(), m.end()) for m in _SHEBANG_LINE_RE.finditer(data)]


def _find_shebang_span(data: bytes) -> tuple[int, int] | None:
    r"""Locate the launcher shebang anywhere in the PE.

    distlib ``t64.exe`` launchers are ~108 KiB, so the shebang sits right after
    the stub and immediately before the appended zip, far past the first 1 KiB.
    Preference order:
      1. candidate directly followed by the appended zip (``\nPK\x03\x04``)
      2. candidate that is an absolute drive shebang (``#!C:\...``)
      3. last candidate in the file
    """
    cands = _shebang_candidates(data)
    if not cands:
        return None
    zip_start = _appended_zip_start(data)
    if zip_start is not None:
        for span in cands:
            tail = data[span[1] : zip_start]
            if tail.strip(b"\r\n") == b"":
                return span
    for span in cands:
        if ABS_SHEBANG_RE.match(data[span[0] : span[1]]):
            return span
    return cands[-1]


def _contains_dev_marker(data: bytes) -> bool:
    return DEV_RUNTIME_MARKER.lower() in data.lower()


def has_absolute_shebang(data: bytes) -> bool:
    """True if any shebang line is drive-absolute or the baked dev path appears."""
    if _contains_dev_marker(data):
        return True
    for start, end in _shebang_candidates(data):
        if ABS_SHEBANG_RE.match(data[start:end]):
            return True
    return False


def rewrite_shebang(data: bytes, new_shebang: bytes = RELATIVE_SHEBANG) -> bytes:
    span = _find_shebang_span(data)
    if span is None:
        raise ValueError("no shebang (#!) interpreter line found in launcher")
    start, end = span
    old_len = end - start
    if len(new_shebang) > old_len:
        raise ValueError(
            f"new shebang longer than original ({len(new_shebang)} > {old_len}); "
            "refusing to shift PE contents"
        )
    # Pad with spaces so the PE stays byte-stable past the shebang field.
    padded = new_shebang + (b" " * (old_len - len(new_shebang)))
    out = bytearray(data)
    out[start:end] = padded
    return bytes(out)


def shebang_is_portable(data: bytes) -> bool:
    """True only if the launcher shebang is exactly the relative form.

    Stricter than "not absolute": a shebang naming some other relative
    interpreter (``#!python.exe``, ``#!..\\pythonw.exe``) would resolve
    against the wrong directory or interpreter on a clean install.
    """
    if _contains_dev_marker(data):
        return False
    span = _find_shebang_span(data)
    if span is None:
        return False
    return data[span[0] : span[1]].rstrip(b" ") == RELATIVE_SHEBANG


def _read_launcher(path: Path) -> bytes:
    if path.is_symlink() or not path.is_file():
        raise SystemExit(f"launcher is not a regular file: {path}")
    if path.stat().st_size > MAX_LAUNCHER_BYTES:
        raise SystemExit(f"launcher is unexpectedly large: {path}")
    return path.read_bytes()


def cmd_rewrite(path: Path) -> None:
    raw = _read_launcher(path)
    if len(raw) < 2 or raw[0] != 0x4D or raw[1] != 0x5A:
        raise SystemExit(f"not a Windows PE (MZ): {path}")
    if shebang_is_portable(raw):
        print(f"OK (already portable): {path}")
        return
    new = rewrite_shebang(raw)
    if not shebang_is_portable(new):
        raise SystemExit(f"rewrite failed to produce a portable shebang: {path}")
    # Atomic replace preserving mode: a crash must not truncate the
    # daemon launcher pip installed.
    mode = stat.S_IMODE(path.stat().st_mode)
    fd, tmp_name = tempfile.mkstemp(
        dir=str(path.parent), prefix=path.name + ".", suffix=".tmp"
    )
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(new)
        os.chmod(tmp_name, mode)
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise
    print(f"Rewrote shebang -> {RELATIVE_SHEBANG.decode('ascii')}: {path}")


def cmd_check(paths: list[Path]) -> int:
    failed = 0
    for path in paths:
        try:
            raw = _read_launcher(path)
        except SystemExit as exc:
            print(f"FAIL {exc}", file=sys.stderr)
            failed += 1
            continue
        if len(raw) < 2 or raw[0] != 0x4D or raw[1] != 0x5A:
            print(f"FAIL not a Windows PE (MZ): {path}", file=sys.stderr)
            failed += 1
            continue
        if not shebang_is_portable(raw):
            span = _find_shebang_span(raw)
            detail = raw[span[0] : span[1]].decode("ascii", "replace") if span else "(no shebang line)"
            print(
                f"FAIL non-portable shebang in {path}: {detail}\n"
                "  Portable Scripts must not hardcode C:\\src\\... or any absolute drive path.\n"
                "  Re-run assemble (rewrite step) or: rewrite-python-launcher-shebang.py --rewrite <exe>",
                file=sys.stderr,
            )
            failed += 1
        else:
            print(f"OK portable shebang: {path}")
    return 1 if failed else 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    g = p.add_mutually_exclusive_group(required=True)
    g.add_argument("--rewrite", type=Path, help="Rewrite one launcher exe in place")
    g.add_argument(
        "--check",
        nargs="+",
        type=Path,
        help="Fail if any launcher still embeds an absolute shebang",
    )
    args = p.parse_args(argv)
    if args.rewrite is not None:
        cmd_rewrite(args.rewrite)
        return 0
    return cmd_check(list(args.check))


if __name__ == "__main__":
    raise SystemExit(main())
