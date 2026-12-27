"""Fetch or check the unmodified upstream print payload for private builds.

The catalog and its member files must never be rebranded or re-signed.
Archive and extracted-file SHA256 pins are from upstream driver v1.4.
No installer, driver registration, DLL loading or billing occurs here.
"""
import argparse
import hashlib
import io
from pathlib import Path, PurePosixPath
import struct
import sys
import urllib.request
import zipfile

BASE = "https://github.com/rustdesk/hbb_common/releases/download/driver"
DRIVER_DIR = "drivers/RustDeskPrinterDriver"
DRIVER_FILES = (
    "RustDeskPrinterDriver-manifest.ini",
    "RustDeskPrinterDriver.cat",
    "RustDeskPrinterDriver.gpd",
    "RustDeskPrinterDriver.inf",
    "RustDeskPrinterDriverRenderFilter-PipelineConfig.xml",
    "RustDeskPrinterDriverRenderFilter.dll",
)
ARCHIVES = {
    "x64": ("", "c4cf4d3b48c4d9079b243edc43bb1db03b076282bc259c9f49883e9db20fa8b5",
            "e90e5d52c8807b4c6293c78a52479338715e0bf396b1b34802777b8c452e6781"),
    "arm64": ("-arm64", "40c54efcb5d8d4c3907295d6f6421fbb3950a5302b198d3e8b34b96fb8a87009",
              "f22341626fadef002800e52b7c41181e15726b1d51271de1d344df6b7982b7d5"),
}
FILE_HASHES = {
    "x64": (
        "c8f6f96e7a3d2e09703ab8a33271d534903c5c3c8b04049f0e8fe58c9107f6af",
        "bde22161590885d54155e133c6bb5d8b3cfe86d6a98d4acebd298559a0dacdda",
        "ed48709c194f3d32603c99af0607b566639f0bb198d721a3e43af29ad76630f6",
        "0fa8a0ed1a2de622386c0dacf024217489a0f158acdb21cb71b8d5736f25692d",
        "435a7f4cf6e2fb449ac34d5b15bca7d77cf7f837752a3389c5d90266f7287d54",
        "43ede110ffb779ec6f28339a11945414696ce55253f7826d5dbb64e9633506cd",
        "2cdd63db0078ab1e3eec260897099545dc39df894a26c6d6badac11d18e99be7",
    ),
    "arm64": (
        "c8f6f96e7a3d2e09703ab8a33271d534903c5c3c8b04049f0e8fe58c9107f6af",
        "b34715e302788af798d8d7c9df0e96e71d91d2c067cf2b0d21922cd005fbef7f",
        "50751080a48c282cffcba98fb753676864db196f1c7afb989a1081ac6f9e3b01",
        "2ece86f3320608b6b7a6fdcca81dfea287b833f9bda5d43c080931a194e12088",
        "435a7f4cf6e2fb449ac34d5b15bca7d77cf7f837752a3389c5d90266f7287d54",
        "d946b22f1980e58b85f61a0feaf50b1902d9fbd486954c13228f61ef5464bc6a",
        "423093ed2c5851645362a6f1801b2555e954d56296a1a88464f28c6bd8e7e00b",
    ),
}
PE_MACHINES = {"x64": 0x8664, "arm64": 0xAA64}
MAX_ZIP = 4 * 1024 * 1024
MAX_MEMBER = 2 * 1024 * 1024


def sha(data):
    return hashlib.sha256(data).hexdigest()


def expected(arch):
    return dict(zip(
        [f"{DRIVER_DIR}/{name}" for name in DRIVER_FILES]
        + ["printer_driver_adapter.dll"], FILE_HASHES[arch]))


def pe_machine(data):
    if data[:2] != b"MZ" or len(data) < 64:
        raise ValueError("Not a PE DLL")
    offset = struct.unpack_from("<I", data, 0x3C)[0]
    if offset + 6 > len(data) or data[offset:offset + 4] != b"PE\0\0":
        raise ValueError("Invalid PE signature")
    return struct.unpack_from("<H", data, offset + 4)[0]


def detect_arch(root):
    with (root / "libzzdesk.dll").open("rb") as f:
        data = f.read(4096)
    machine = pe_machine(data)
    for arch, value in PE_MACHINES.items():
        if value == machine:
            return arch
    raise ValueError(f"Unsupported Windows PE machine {machine:#x}")


def check_bytes(relative, data, arch):
    if sha(data) != expected(arch)[relative]:
        raise ValueError(f"Printer payload SHA-256 mismatch: {relative}")
    if relative.lower().endswith(".dll") and pe_machine(data) != PE_MACHINES[arch]:
        raise ValueError(f"Wrong printer DLL architecture: {relative}")


def verify_payload(root, arch=None):
    root = Path(root)
    arch = arch or detect_arch(root)
    if (root / "libzzdesk.dll").exists() and detect_arch(root) != arch:
        raise ValueError("Printer payload architecture differs from libzzdesk.dll")
    driver = root / DRIVER_DIR
    if not driver.is_dir() or driver.is_symlink():
        raise ValueError(f"Missing signed printer payload: {driver}")
    # Case-insensitive spelling is allowed on Windows; catalog bytes stay fixed.
    names = {p.name.lower() for p in driver.iterdir() if p.is_file() and not p.is_symlink()}
    if names != {n.lower() for n in DRIVER_FILES} or any(p.is_dir() for p in driver.iterdir()):
        raise ValueError(f"Unexpected/incomplete signed printer directory: {driver}")
    for relative in expected(arch):
        path = root / relative
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"Missing printer payload: {path}")
        check_bytes(relative, path.read_bytes(), arch)
    print(f"Verified original upstream printer payload ({arch}): 7 files")
    return arch


def archive(cache, name, digest, fetch):
    cache = Path(cache)
    path = cache / name
    if path.exists():
        data = path.read_bytes()
    elif fetch:
        cache.mkdir(parents=True, exist_ok=True)
        request = urllib.request.Request(f"{BASE}/{name}", headers={"User-Agent": "ZZDesk-printer-preflight"})
        with urllib.request.urlopen(request, timeout=60) as response:
            if not response.geturl().startswith("https://"):
                raise ValueError("Printer download redirected outside HTTPS")
            data = response.read(MAX_ZIP + 1)
        if len(data) > MAX_ZIP or sha(data) != digest:
            raise ValueError(f"Downloaded printer archive SHA-256 mismatch: {name}")
        with path.open("xb") as f:
            f.write(data)
    else:
        raise ValueError(f"Missing pinned archive {path}; use --fetch explicitly")
    if len(data) > MAX_ZIP or sha(data) != digest:
        raise ValueError(f"Printer archive SHA-256 mismatch: {name}")
    return data


def unzip_expected(blob, members):
    result = {}
    with zipfile.ZipFile(io.BytesIO(blob)) as archive_zip:
        for info in archive_zip.infolist():
            name = info.orig_filename
            if name != info.filename:
                raise ValueError(f"Normalized or truncated ZIP member: {name}")
            path = PurePosixPath(name)
            if path.is_absolute() or ".." in path.parts or chr(92) in name or info.flag_bits & 1:
                raise ValueError(f"Unsafe ZIP member: {name}")
            if (info.external_attr >> 16) & 0xF000 == 0xA000:
                raise ValueError(f"Symlink ZIP member: {name}")
            if info.is_dir():
                if name.rstrip("/") not in {str(PurePosixPath(x).parent) for x in members}:
                    raise ValueError(f"Unexpected ZIP directory: {name}")
                continue
            key = name.lower()
            if key not in members or key in result or info.file_size > MAX_MEMBER:
                raise ValueError(f"Unexpected/duplicate/oversized ZIP member: {name}")
            result[key] = archive_zip.read(info)
        if set(result) != set(members):
            raise ValueError("Incomplete printer archive")
    return {members[key]: data for key, data in result.items()}


def stage(root, cache, arch, fetch=False):
    root = Path(root)
    if (root / "libzzdesk.dll").exists() and detect_arch(root) != arch:
        raise ValueError("Printer payload architecture differs from libzzdesk.dll")
    suffix, driver_digest, adapter_digest = ARCHIVES[arch]
    driver_name = f"rustdesk_printer_driver_v4-1.4{suffix}"
    adapter_name = f"printer_driver_adapter{suffix}"
    files = unzip_expected(
        archive(cache, driver_name + ".zip", driver_digest, fetch),
        {f"{driver_name}/{name}".lower(): f"{DRIVER_DIR}/{name}" for name in DRIVER_FILES})
    files.update(unzip_expected(
        archive(cache, adapter_name + ".zip", adapter_digest, fetch),
        {f"{adapter_name}.dll": "printer_driver_adapter.dll"}))
    # Verify every byte before staging any files.
    for relative, data in files.items():
        check_bytes(relative, data, arch)
        path = root / relative
        if path.exists() and (not path.is_file() or path.is_symlink() or path.read_bytes() != data):
            raise ValueError(f"Refusing to replace a different existing payload: {path}")
    root.mkdir(parents=True, exist_ok=True)
    for relative, data in files.items():
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.exists():
            with path.open("xb") as f:
                f.write(data)
    verify_payload(root, arch)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="Windows Release payload root")
    parser.add_argument("--arch", choices=ARCHIVES)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--fetch", action="store_true", help="fetch exact pinned archives")
    parser.add_argument("--check", action="store_true", help="verify existing release bytes only")
    args = parser.parse_args()
    try:
        if args.check:
            verify_payload(args.root, args.arch)
        else:
            if args.cache is None:
                parser.error("--cache is required for staging")
            stage(args.root, args.cache, args.arch or detect_arch(args.root), args.fetch)
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
