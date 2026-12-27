"""Build only the existing pinned MIT privacy UI helper, without running it."""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess

URL = "https://github.com/rustdesk-org/RustDeskTempTopMostWindow.git"
COMMIT = "ecd8d6a139eee76845ea66423fb739af450fda90"
TREE = "96b0b7b5c54638699b00f9ac56240580ad17edc2"
LICENSE_LF = "51051ced5eb7a5dfcbd39653cacd5e89d47f2ea305e1b00527d713fe36ce5fff"
LICENSE_CRLF = "86f8a47a93d7d475dcffb72dcd5a08cd73f9afb4653a6aeb7463ec19f698540e"
PAIRS = (
    (b'_T("RustDeskPrivacyWindow");', b'_T("ZZDeskPrivacyWindow");'),
    (b'_T("RustDeskPrivacyWindowClass");', b'_T("ZZDeskPrivacyWindowClass");'),
)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", required=True, type=Path, help="new scratch checkout only")
    p.add_argument("--output", required=True, type=Path, help="new artifact directory only")
    p.add_argument("--arch", required=True, choices=["x64", "arm64"])
    p.add_argument("--msbuild", default="msbuild")
    p.add_argument("--sdk", default="10.0")
    p.add_argument("--toolset", default="v143")
    args = p.parse_args()
    source, output = args.source.resolve(), args.output.resolve()
    if source.exists() or output.exists():
        raise ValueError("Refusing to overwrite existing source/output directories")
    source.mkdir(parents=True)
    def git(*cmd, read=False):
        if read:
            return subprocess.check_output(["git", *cmd], cwd=source)
        subprocess.run(["git", *cmd], cwd=source, check=True)
    git("init", "-q")
    git("config", "core.autocrlf", "true")
    git("remote", "add", "origin", URL)
    git("-c", "http.sslVerify=true", "fetch", "--depth", "1", "origin", COMMIT)
    git("checkout", "--detach", "FETCH_HEAD")
    if git("rev-parse", "HEAD", read=True).decode().strip() != COMMIT or git("rev-parse", "HEAD^{tree}", read=True).decode().strip() != TREE:
        raise ValueError("Wrong upstream source revision")
    git("fsck", "--strict")
    raw_license = git("show", "HEAD:LICENSE", read=True)
    if sha(raw_license) != LICENSE_LF or sha((source / "LICENSE").read_bytes()) != LICENSE_CRLF:
        raise ValueError("Original MIT notice mismatch")
    target = source / "WindowInjection/dllmain.cpp"
    original = target.read_bytes()
    updated = original
    for old, new in PAIRS:
        if updated.count(old) != 1:
            raise ValueError("Unexpected existing privacy UI identifier")
        updated = updated.replace(old, new)
    target.write_bytes(updated)
    if git("diff", "--name-only", read=True).decode().splitlines() != ["WindowInjection/dllmain.cpp"]:
        raise ValueError("Unexpected source change")
    git("-c", "core.whitespace=cr-at-eol", "diff", "--check")
    platform = "x64" if args.arch == "x64" else "ARM64"
    subprocess.run([
        args.msbuild, "WindowInjection/WindowInjection.vcxproj", "/t:Build",
        "/p:Configuration=Release", f"/p:Platform={platform}",
        f"/p:PlatformToolset={args.toolset}", f"/p:WindowsTargetPlatformVersion={args.sdk}",
        "/m:2", "/v:minimal",
    ], cwd=source, check=True)
    dll = source / f"WindowInjection/{platform}/Release/WindowInjection.dll"
    data = dll.read_bytes()
    from prepare_windows_privacy_payload import check_helper
    digest = sha(data)
    check_helper(data, args.arch, digest)
    output.mkdir(parents=True)
    shutil.copyfile(dll, output / "WindowInjection.dll")
    shutil.copyfile(source / "LICENSE", output / "LICENSE")
    (output / "helper.sha256").write_text(digest + "\n", encoding="ascii")
    print(f"Verified static helper ({args.arch}) SHA256={digest}")


if __name__ == "__main__":
    main()
