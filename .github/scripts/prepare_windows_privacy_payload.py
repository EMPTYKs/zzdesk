"""Stage/check the exact privacy dependencies; never load DLLs or install drivers."""
import argparse
import hashlib
import io
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import urllib.request
import zipfile

SOURCE = "https://github.com/rustdesk-org/RustDeskTempTopMostWindow.git"
COMMIT = "ecd8d6a139eee76845ea66423fb739af450fda90"
LICENSE_HASH = "86f8a47a93d7d475dcffb72dcd5a08cd73f9afb4653a6aeb7463ec19f698540e"
LOCAL_X64_HELPER = "517c24861446609a7ce47897b265a94085083502f24a3efe1d3331ae79eae725"
HELPER = "WindowInjection.dll"
NOTICE = "licenses/WindowInjection-LICENSE.txt"
ZIP_NAME = "usbmmidd_v2.zip"
ZIP_URL = "https://github.com/rustdesk-org/rdev/releases/download/usbmmidd_v2/" + ZIP_NAME
ZIP_HASH = "629b51e9944762bae73948171c65d09a79595cf4c771a82ebc003fbba5b24f51"
DRIVER = "usbmmidd_v2"
DRIVER_HASHES = {
    f"{DRIVER}/License.txt": "44c73fc4110979899dbb5054662de581f7d4350939f19bb2d50574f613314ba2",
    f"{DRIVER}/idd_instructions.txt": "4928ad8aca39eec287d5ceaaf13f0e44a29f519821b495898692a62ece97c4c3",
    f"{DRIVER}/usbmmIdd.inf": "a8750ca15a86742f3012886c9932bb974158cd2d9779cf891c730d976a47726a",
    f"{DRIVER}/usbmmidd.cat": "470149c4cf9970ba59070aa7c9409c9f63a15727de99bab53e7e51f55310779f",
    f"{DRIVER}/x64/usbmmIdd.dll": "dc135d675127113915a7e5aa9fe57c84edad6be41d0890b265ef124ab26ea9e3",
}
IGNORED_ZIP = {f"{DRIVER}/{name}" for name in (
    "deviceinstaller.exe", "deviceinstaller64.exe", "usbmmidd.bat",
    "Win32/", "Win32/usbmmIdd.dll", "x64/",
)}
ARCH = {"x64": 0x8664, "arm64": 0xAA64}
MAX_ZIP = 1024 * 1024
MAX_FILE = 4 * 1024 * 1024


def sha(data):
    return hashlib.sha256(data).hexdigest()


def bytes_from(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_FILE:
        raise ValueError(f"Missing, unsafe or oversized file: {path.name}")
    return path.read_bytes()


def machine(data):
    if len(data) < 64 or data[:2] != b"MZ":
        raise ValueError("Not a PE image")
    off = struct.unpack_from("<I", data, 0x3c)[0]
    if off + 24 > len(data) or data[off:off+4] != b"PE\0\0":
        raise ValueError("Invalid PE header")
    return struct.unpack_from("<H", data, off+4)[0]


def architecture(root):
    path = root / "libzzdesk.dll"
    with path.open("rb") as fp:
        value = machine(fp.read(4096))
    for name, pe in ARCH.items():
        if value == pe:
            return name
    raise ValueError("Unsupported privacy payload architecture")


def expected_helper(arch, supplied=None):
    digest = supplied or os.environ.get("ZZDESK_PRIVACY_HELPER_SHA256")
    if not digest and arch == "x64":
        digest = LOCAL_X64_HELPER
    if not digest or len(digest) != 64 or any(c not in "0123456789abcdefABCDEF" for c in digest):
        raise ValueError("Expected helper SHA256 is required from the verified build/signing stage")
    return digest.lower()


def check_helper(data, arch, digest):
    if sha(data) != digest or machine(data) != ARCH[arch]:
        raise ValueError("Wrong helper SHA256 or PE architecture")
    for name in ("ZZDeskPrivacyWindow\0", "ZZDeskPrivacyWindowClass\0"):
        if name.encode("utf-16le") not in data:
            raise ValueError("Privacy helper window-name contract mismatch")


def archive(cache, fetch=False):
    path = cache / ZIP_NAME
    if not path.exists():
        if not fetch:
            raise ValueError("Missing pinned driver zip; use --fetch explicitly")
        request = urllib.request.Request(ZIP_URL, headers={"User-Agent": "ZZDesk-privacy-preflight"})
        with urllib.request.urlopen(request, timeout=60) as response:
            if not response.geturl().startswith("https://"):
                raise ValueError("Unexpected non-HTTPS redirect")
            data = response.read(MAX_ZIP+1)
        if len(data) > MAX_ZIP or sha(data) != ZIP_HASH:
            raise ValueError("Wrong official Amyuni archive SHA256")
        cache.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as fp:
            fp.write(data)
    data = bytes_from(path)
    if len(data) > MAX_ZIP or sha(data) != ZIP_HASH:
        raise ValueError("Wrong official Amyuni archive SHA256")
    return data


def driver_files(blob):
    result = {}
    seen = set()
    with zipfile.ZipFile(io.BytesIO(blob)) as z:
        for entry in z.infolist():
            name = entry.filename
            if (name != entry.orig_filename or name in seen or
                entry.flag_bits & 1 or (entry.external_attr >> 16) & 0xf000 == stat.S_IFLNK):
                raise ValueError("Unsafe or duplicate ZIP member")
            seen.add(name)
            if name in IGNORED_ZIP:
                continue
            if name not in DRIVER_HASHES or entry.file_size > MAX_FILE:
                raise ValueError("Unexpected ZIP member")
            result[name] = z.read(entry)
    if set(result) != set(DRIVER_HASHES):
        raise ValueError("Incomplete Amyuni x64 files")
    for name, digest in DRIVER_HASHES.items():
        if sha(result[name]) != digest:
            raise ValueError("Changed official driver file: " + name)
    if machine(result[f"{DRIVER}/x64/usbmmIdd.dll"]) != ARCH["x64"]:
        raise ValueError("Wrong driver PE architecture")
    return result


def safe_target(root, relative):
    path = root / relative
    for node in (root, *[root.joinpath(*Path(relative).parts[:i]) for i in range(1, len(Path(relative).parts)+1)]):
        if node.exists() or node.is_symlink():
            info = node.lstat()
            if node.is_symlink() or getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 1024):
                raise ValueError("Refusing to use a reparse point in payload")
    return path


def signtool():
    cmd = shutil.which("signtool.exe")
    if cmd:
        return cmd
    sdk = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits/10/bin"
    for folder in sorted(sdk.glob("10.*"), reverse=True):
        exe = folder / "x64/signtool.exe"
        if exe.is_file():
            return str(exe)
    raise ValueError("Windows SDK signtool is required to verify driver catalog")


def verify_catalog(root):
    catalog = safe_target(root, f"{DRIVER}/usbmmidd.cat")
    for member in (f"{DRIVER}/usbmmIdd.inf", f"{DRIVER}/x64/usbmmIdd.dll"):
        for policy in ("/kp", "/pa"):
            subprocess.run([signtool(), "verify", policy, "/c", str(catalog), str(safe_target(root, member))], check=True)


def check_payload(root, arch=None, helper_sha=None, catalog=True):
    root = Path(root)
    arch = arch or architecture(root)
    if (root / "libzzdesk.dll").exists() and architecture(root) != arch:
        raise ValueError("Payload and application architecture differ")
    check_helper(bytes_from(safe_target(root, HELPER)), arch, expected_helper(arch, helper_sha))
    if sha(bytes_from(safe_target(root, NOTICE))) != LICENSE_HASH:
        raise ValueError("Missing or changed original helper MIT notice")
    driver = safe_target(root, DRIVER)
    if arch == "arm64":
        if driver.exists():
            raise ValueError("AMD64 Amyuni driver must not ship in ARM64 installer")
        return arch
    if not driver.is_dir():
        raise ValueError("Missing Amyuni x64 payload")
    # Inspect only known directory levels; do not recurse into junctions.
    expected_root = {"license.txt", "idd_instructions.txt", "usbmmidd.inf", "usbmmidd.cat", "x64"}
    if {entry.name.lower() for entry in driver.iterdir()} != expected_root:
        raise ValueError("Unexpected or missing Amyuni driver files")
    x64 = safe_target(root, f"{DRIVER}/x64")
    if not x64.is_dir() or {entry.name.lower() for entry in x64.iterdir()} != {"usbmmidd.dll"}:
        raise ValueError("Unexpected or missing Amyuni x64 files")
    for relative, digest in DRIVER_HASHES.items():
        data = bytes_from(safe_target(root, relative))
        if sha(data) != digest:
            raise ValueError("Changed official driver file: " + relative)
    if machine(bytes_from(safe_target(root, f"{DRIVER}/x64/usbmmIdd.dll"))) != ARCH["x64"]:
        raise ValueError("Wrong driver PE architecture")
    if catalog:
        verify_catalog(root)
    return arch


def stage(root, helper, license_file, cache, arch, helper_sha=None, fetch=False):
    root = Path(root)
    if (root / "libzzdesk.dll").exists() and architecture(root) != arch:
        raise ValueError("Payload and application architecture differ")
    data = bytes_from(helper)
    check_helper(data, arch, expected_helper(arch, helper_sha))
    notice = bytes_from(license_file)
    if sha(notice) != LICENSE_HASH:
        raise ValueError("Original helper MIT notice hash mismatch")
    required = {HELPER: data, NOTICE: notice}
    if arch == "x64":
        required.update(driver_files(archive(cache, fetch)))
    elif safe_target(root, DRIVER).exists():
        raise ValueError("Unexpected AMD64 driver in ARM64 payload")
    for name, content in required.items():
        path = safe_target(root, name)
        if path.exists() and bytes_from(path) != content:
            raise ValueError("Refusing to replace different existing payload: " + name)
    for name, content in required.items():
        path = safe_target(root, name)
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.exists():
            with path.open("xb") as fp:
                fp.write(content)
    check_payload(root, arch, helper_sha)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("--arch", choices=ARCH)
    p.add_argument("--helper", type=Path)
    p.add_argument("--license", type=Path)
    p.add_argument("--cache", type=Path)
    p.add_argument("--helper-sha256")
    p.add_argument("--fetch", action="store_true")
    p.add_argument("--check", action="store_true")
    a = p.parse_args()
    try:
        arch = a.arch or architecture(a.root)
        if a.check:
            check_payload(a.root, arch, a.helper_sha256)
        else:
            if not a.helper or not a.license or (arch == "x64" and not a.cache):
                p.error("--helper, --license, and for x64 --cache are required")
            stage(a.root, a.helper, a.license, a.cache, arch, a.helper_sha256, a.fetch)
        print(f"Verified privacy payload ({arch}): {'7 files' if arch == 'x64' else '2 files; no Amyuni driver'}")
    except (OSError, ValueError, zipfile.BadZipFile, subprocess.CalledProcessError) as e:
        print("ERROR:", e, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
