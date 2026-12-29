"""Windows compatibility for the portable jmwalletd runtime.

JoinMarket NG 0.44.1 jmcore calls ``os.fchmod`` when loading config and
writing private files. That function does not exist on Windows, so the
daemon exits immediately with:

    Failed to load config ... module 'os' has no attribute 'fchmod'

This module is imported automatically when site is enabled in the
embeddable CPython tree (``import site`` in python311._pth). It defines a
best-effort ``os.fchmod`` on platforms that lack one so the daemon can
start. POSIX mode bits are not fully honored on NTFS: this shim does NOT
restrict NTFS ACLs and must not be treated as access control. The
installer sets explicit ACLs on the data directories, and the GUI keeps
them under the app's private runtime path.

Honest limits (): errors are swallowed (crashing the daemon on
a best-effort chmod is worse), only the NTFS read-only attribute is
toggled, and the path is resolved from the handle then chmod'ed by name
-- a same-user TOCTOU window exists between resolution and chmod. This
shim is a startup compatibility aid, never access control; private-file
protection rests entirely on the data-directory ACLs. Recheck on the
JoinMarket NG 0.45.0 re-pin whether upstream still calls os.fchmod.
"""

from __future__ import annotations

import os

if not hasattr(os, "fchmod"):

    def _fchmod(fd: int, mode: int) -> None:
        # Windows has no os.fchmod. Try to resolve the path from the handle
        # and apply os.chmod (only the read-only attribute is meaningful).
        # If that fails, swallow the error: crashing the daemon is worse.
        try:
            if isinstance(fd, bool) or not isinstance(fd, int) or fd < 0:
                return
            if isinstance(mode, bool) or not isinstance(mode, int):
                return
            import msvcrt
            import ctypes
            from ctypes import wintypes

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            GetFinalPathNameByHandleW = kernel32.GetFinalPathNameByHandleW
            GetFinalPathNameByHandleW.argtypes = [
                wintypes.HANDLE,
                wintypes.LPWSTR,
                wintypes.DWORD,
                wintypes.DWORD,
            ]
            GetFinalPathNameByHandleW.restype = wintypes.DWORD
            handle = msvcrt.get_osfhandle(fd)
            buf = ctypes.create_unicode_buffer(4096)
            n = GetFinalPathNameByHandleW(handle, buf, 4096, 0)
            if n == 0 or n >= 4096:
                return
            path = buf.value
            if path.startswith("\\\\?\\UNC\\"):
                path = "\\\\" + path[8:]
            elif path.startswith("\\\\?\\"):
                path = path[4:]
            # Only the read-only attribute is meaningful for os.chmod on
            # Windows; pass a plain mode so no other bits are implied.
            os.chmod(path, 0o600 if mode & 0o200 else 0o400)
        except Exception:
            return

    os.fchmod = _fchmod  # type: ignore[attr-defined, method-assign]

def _install_proactor_10054_filter() -> None:
    """Suppress harmless Windows ProactorEventLoop ConnectionResetError [WinError 10054]
    tracebacks emitted during _ProactorBasePipeTransport._call_connection_lost when
    a local HTTP or Tor peer closes a socket before teardown finishes.

    All other exceptions are forwarded unchanged so real errors are never hidden.
    """
    try:
        import asyncio.proactor_events as _pe

        transport_cls = getattr(_pe, "_ProactorBasePipeTransport", None)
        orig = getattr(transport_cls, "_call_connection_lost", None)
        if transport_cls is None or orig is None or getattr(orig, "_velum_10054_wrapped", False):
            return

        def _quiet_call_connection_lost(self, exc):  # type: ignore[no-untyped-def]
            try:
                return orig(self, exc)
            except ConnectionResetError as err:
                if getattr(err, "winerror", None) == 10054:
                    return None
                raise
            except OSError as err:
                if getattr(err, "winerror", None) == 10054:
                    return None
                raise

        _quiet_call_connection_lost._velum_10054_wrapped = True  # type: ignore[attr-defined]
        transport_cls._call_connection_lost = _quiet_call_connection_lost  # type: ignore[method-assign]
    except Exception:
        return


_install_proactor_10054_filter()
