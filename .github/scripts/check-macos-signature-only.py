#!/usr/bin/env python3
"""Require that a re-sign changes no executable bytes or application resources."""
import hashlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

old, new = map(Path, sys.argv[1:])
mach_magic = {b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
              b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce",
              b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
              b"\xca\xfe\xba\xbf", b"\xbf\xba\xfe\xca"}

def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()

def describe(root, scratch):
    out = {}
    code = 0
    for file in sorted(root.rglob("*")):
        rel = file.relative_to(root)
        if "_CodeSignature" in rel.parts:
            continue
        if file.is_symlink():
            # CodeResources aliases refer only to nested signature metadata.
            if file.name == "CodeResources":
                continue
            out[rel] = ("symlink", file.readlink().as_posix())
        elif file.is_file():
            with file.open("rb") as f:
                magic = f.read(4)
            if magic in mach_magic:
                tmp = scratch / "binary"
                shutil.copyfile(file, tmp)
                subprocess.run(["codesign", "--remove-signature", str(tmp)], check=True,
                               stdout=subprocess.DEVNULL)
                out[rel] = ("mach-o-unsigned", digest(tmp))
                tmp.unlink()
                code += 1
            else:
                out[rel] = ("resource", digest(file))
    return code, out

with tempfile.TemporaryDirectory() as d:
    old_count, old_map = describe(old, Path(d))
    new_count, new_map = describe(new, Path(d))
assert old_count == new_count and old_count > 2, (old_count, new_count)
different = sorted(k for k in old_map.keys() | new_map.keys() if old_map.get(k) != new_map.get(k))
assert not different, f"Non-signature differences: {different}"
print(f"PASS: {old_count} Mach-O unsigned-file hashes identical; {len(old_map)} resources/symlinks unchanged except signatures")
for path, (kind, sha) in sorted(old_map.items()):
    if kind == "mach-o-unsigned":
        print(sha, path)
