"""Printer payload tests. Set ZZDESK_TEST_PRINTER_CACHE to verify official archives."""
import io
import os
from pathlib import Path
import struct
import tempfile
import unittest
import zipfile

from prepare_windows_printer_payload import (
    ARCHIVES, DRIVER_DIR, archive, detect_arch, expected, pe_machine,
    stage, unzip_expected, verify_payload,
)


def zip_bytes(members):
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w") as zip_file:
        for name, data in members:
            zip_file.writestr(name, data)
    return stream.getvalue()


def fake_pe(machine):
    data = bytearray(128)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, 64)
    data[64:68] = b"PE\0\0"
    struct.pack_into("<H", data, 68, machine)
    return bytes(data)


class PayloadTests(unittest.TestCase):
    def test_zip_allowlist(self):
        self.assertEqual(unzip_expected(zip_bytes([("a/file", b"ok")]), {"a/file": "safe"}), {"safe": b"ok"})

    def test_zip_traversal_and_unexpected_member(self):
        for name in ("../file", "/file", "a/../file", "a/extra"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                unzip_expected(zip_bytes([(name, b"bad")]), {"a/file": "safe"})
        # ZipInfo normalizes the host OS separator on Windows; mutate only the
        # synthetic filename fields to test an actual backslash ZIP entry.
        blob = zip_bytes([("a/file", b"bad")]).replace(b"a/file", b"a" + bytes([92]) + b"file")
        with self.assertRaises(ValueError):
            unzip_expected(blob, {"a/file": "safe"})

    def test_zip_case_duplicate(self):
        with self.assertRaises(ValueError):
            unzip_expected(zip_bytes([("a/file", b"a"), ("A/FILE", b"b")]), {"a/file": "safe"})

    def test_missing_and_wrong_arch(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "libzzdesk.dll").write_bytes(fake_pe(0x8664))
            self.assertEqual(detect_arch(root), "x64")
            with self.assertRaisesRegex(ValueError, "architecture differs"):
                stage(root, root, "arm64")
            with self.assertRaisesRegex(ValueError, "Missing signed printer"):
                verify_payload(root)
        with self.assertRaises(ValueError):
            pe_machine(b"not a DLL")

    def test_archive_wrong_hash(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory)
            (cache / "archive.zip").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                archive(cache, "archive.zip", ARCHIVES["x64"][1], False)

    @unittest.skipUnless(os.getenv("ZZDESK_TEST_PRINTER_CACHE"), "official cache not provided")
    def test_real_payload_both_arches_and_tampering(self):
        cache = Path(os.environ["ZZDESK_TEST_PRINTER_CACHE"])
        for arch, machine in (("x64", 0x8664), ("arm64", 0xAA64)):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "libzzdesk.dll").write_bytes(fake_pe(machine))
                stage(root, cache, arch)
                self.assertEqual(verify_payload(root), arch)
                stage(root, cache, arch)  # idempotent
                for relative in expected(arch):
                    self.assertTrue((root / relative).is_file())
                adapter = root / "printer_driver_adapter.dll"
                adapter.write_bytes(b"tampered")
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    verify_payload(root)
                with self.assertRaisesRegex(ValueError, "Refusing to replace"):
                    stage(root, cache, arch)
                adapter.unlink()
                with self.assertRaisesRegex(ValueError, "Missing printer payload"):
                    verify_payload(root)


if __name__ == "__main__":
    unittest.main()
