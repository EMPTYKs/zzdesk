"""Check the Windows native DLL in an isolated process before packaging."""
import ctypes
import os
import pathlib
import sys

def main():
    if os.name != "nt":
        raise SystemExit("Windows loader check requires Windows")
    if len(sys.argv) != 2:
        raise SystemExit("Usage: check_windows_native_loader.py path/to/libzzdesk.dll")
    dll = pathlib.Path(sys.argv[1]).resolve(strict=True)
    # Use the DLL's own directory and Windows system dependencies only, not
    # user PATH or installed development SDKs. No exported functions are called:
    # loading the DLL and resolving symbols must not start the remote service.
    try:
        native = ctypes.WinDLL(str(dll), winmode=0x00000900)
    except OSError as e:
        raise SystemExit(f"Native Windows loader: FAIL: {e}") from e
    for name in ("zzdesk_core_main_args", "free_c_args", "get_zzdesk_app_name",
                 "zzdesk_is_disable_installation"):
        try:
            getattr(native, name)
        except AttributeError:
            raise SystemExit("Missing runner export: " + name)
    print("Native Windows loader and required exports: PASS")

if __name__ == "__main__":
    main()
