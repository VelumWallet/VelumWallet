"""Windows stand-in for the POSIX ``fcntl`` module.

JoinMarket NG 0.44.1 imports ``fcntl`` at module load in ``jmwalletd.wallet_ops``
(and later in history / UTXO metadata locking). CPython on Windows has no
``fcntl``, so the portable daemon dies with ``ModuleNotFoundError: No module
named 'fcntl'`` after config load.

This file is installed as ``Lib/site-packages/fcntl.py`` in the embeddable
runtime only. It implements the ``flock`` constants and call used by
JoinMarket, using ``LockFileEx`` / ``UnlockFileEx``. It is not a complete
POSIX ``fcntl`` and is not from upstream.

Semantics note (, recheck for JoinMarket NG 0.45.0): POSIX
flock is advisory and per open-file-description; LockFileEx is a
mandatory whole-range lock enforced by the OS, so a second process
opening the locked file for writing can fail where POSIX would only
block on flock. PoDLE commitment-history and history.csv locking under
0.45.0 (concurrent taker/maker/tumbler, restart-and-retry) must be
re-verified on Windows against this shim; if upstream changed its
locking calls, this file changes in the same re-pin.
"""

from __future__ import annotations

import errno

try:
    import msvcrt
    from ctypes import POINTER, Structure, Union, byref, c_void_p, c_uint64, windll, wintypes
except ImportError:  # pragma: no cover - POSIX hosts can still unit-test _fileno
    msvcrt = None
    POINTER = Structure = Union = byref = c_void_p = c_uint64 = windll = wintypes = None

# Values match Linux <fcntl.h> so existing bit combinations keep working.
LOCK_SH = 1
LOCK_EX = 2
LOCK_NB = 4
LOCK_UN = 8

LOCKFILE_FAIL_IMMEDIATELY = 0x00000001
LOCKFILE_EXCLUSIVE_LOCK = 0x00000002
ERROR_LOCK_VIOLATION = 33
ERROR_SHARING_VIOLATION = 32
ERROR_NOT_LOCKED = 158

if windll is not None:
    kernel32 = windll.kernel32

    class _Offset(Structure):
        _fields_ = [("Offset", wintypes.DWORD), ("OffsetHigh", wintypes.DWORD)]

    class _OverlappedUnion(Union):
        _fields_ = [("ofs", _Offset), ("Pointer", c_void_p)]

    class OVERLAPPED(Structure):
        # Internal / InternalHigh are ULONG_PTR (pointer-sized). The portable
        # runtime is 64-bit Windows, so these are 8 bytes.
        _fields_ = [
            ("Internal", c_uint64),
            ("InternalHigh", c_uint64),
            ("_u", _OverlappedUnion),
            ("hEvent", wintypes.HANDLE),
        ]

    LockFileEx = kernel32.LockFileEx
    LockFileEx.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        POINTER(OVERLAPPED),
    ]
    LockFileEx.restype = wintypes.BOOL

    UnlockFileEx = kernel32.UnlockFileEx
    UnlockFileEx.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        POINTER(OVERLAPPED),
    ]
    UnlockFileEx.restype = wintypes.BOOL

    GetLastError = kernel32.GetLastError
    GetLastError.restype = wintypes.DWORD
else:  # pragma: no cover
    kernel32 = LockFileEx = UnlockFileEx = GetLastError = OVERLAPPED = None


def _fileno(fd):
    """Accept a POSIX-style fd or a file object, as ``fcntl.flock`` does."""
    fileno = getattr(fd, "fileno", None)
    if callable(fileno):
        fd = fileno()
    if isinstance(fd, bool) or not isinstance(fd, int) or fd < 0:
        raise ValueError(f"invalid file descriptor: {fd!r}")
    return fd


def _validate_operation(operation) -> int:
    if isinstance(operation, bool) or not isinstance(operation, int):
        raise ValueError(f"invalid flock operation: {operation!r}")
    known = LOCK_SH | LOCK_EX | LOCK_NB | LOCK_UN
    if operation & ~known:
        raise ValueError(f"unknown flock operation bits: {operation!r}")
    if operation & LOCK_SH and operation & LOCK_EX:
        raise ValueError("LOCK_SH and LOCK_EX are mutually exclusive")
    if operation & LOCK_UN and operation != LOCK_UN:
        raise ValueError("LOCK_UN must not be combined with other flags")
    if not operation & (LOCK_SH | LOCK_EX | LOCK_UN):
        raise ValueError("flock operation must request LOCK_SH, LOCK_EX, or LOCK_UN")
    return operation


def _handle(fd) -> int:
    if msvcrt is None:
        raise OSError("fcntl.flock is only available on Windows in this shim")
    return msvcrt.get_osfhandle(_fileno(fd))


def _overlapped_zero() -> OVERLAPPED:
    ov = OVERLAPPED()
    ov.Internal = 0
    ov.InternalHigh = 0
    ov._u.ofs.Offset = 0
    ov._u.ofs.OffsetHigh = 0
    ov.hEvent = None
    return ov


def flock(fd, operation: int) -> None:
    """Advisory whole-file lock, enough for JoinMarket's ``fcntl.flock`` uses."""
    operation = _validate_operation(operation)
    handle = _handle(fd)
    ov = _overlapped_zero()
    # Largest range LockFileEx accepts, from offset 0, like flock(2).
    low = 0xFFFFFFFF
    high = 0xFFFFFFFF

    if operation & LOCK_UN:
        if not UnlockFileEx(handle, 0, low, high, byref(ov)):
            err = GetLastError()
            if err == ERROR_NOT_LOCKED:
                return
            raise OSError(err, "UnlockFileEx failed")
        return

    flags = 0
    if operation & LOCK_EX:
        flags |= LOCKFILE_EXCLUSIVE_LOCK
    if operation & LOCK_NB:
        flags |= LOCKFILE_FAIL_IMMEDIATELY

    if not LockFileEx(handle, flags, 0, low, high, byref(ov)):
        err = GetLastError()
        if err in {ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION}:
            raise BlockingIOError(errno.EAGAIN, "The file is locked")
        raise OSError(err, "LockFileEx failed")
