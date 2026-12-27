"""Offline synthetic structure tests; no device changes or real network."""
import io
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import prepare_windows_privacy_payload as p


def fake_pe(arch, helper=False):
    data = bytearray(128)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3c, 64)
    data[64:68] = b"PE\0\0"
    struct.pack_into("<H", data, 68, p.ARCH[arch])
    if helper:
        for name in ("ZZDeskPrivacyWindow\0", "ZZDeskPrivacyWindowClass\0"):
            data.extend(name.encode("utf-16le"))
    return bytes(data)


def zip_bytes(files):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, data in files:
            z.writestr(name, data)
    return buf.getvalue()


class PrivacyTests(unittest.TestCase):
    def test_helper_pin_and_arch(self):
        data = fake_pe("x64", True)
        p.check_helper(data, "x64", p.sha(data))
        with self.assertRaises(ValueError):
            p.check_helper(data + b"x", "x64", p.sha(data))
        with self.assertRaises(ValueError):
            p.check_helper(data, "arm64", p.sha(data))
        wrong = fake_pe("x64")
        with self.assertRaises(ValueError):
            p.check_helper(wrong, "x64", p.sha(wrong))

    def test_archive_fail_closed(self):
        with self.assertRaises(zipfile.BadZipFile):
            p.driver_files(b"invalid ZIP")
        with self.assertRaises(ValueError):
            p.driver_files(zip_bytes([("../escape.dll", b"x")]))
        with self.assertRaises(ValueError):
            p.driver_files(zip_bytes([]))
        files = {name: b"fixture" for name in p.DRIVER_HASHES}
        files[f"{p.DRIVER}/x64/usbmmIdd.dll"] = fake_pe("x64")
        pins = {key: p.sha(value) for key, value in files.items()}
        with patch.object(p, "DRIVER_HASHES", pins):
            self.assertEqual(p.driver_files(zip_bytes(files.items())), files)
            files[f"{p.DRIVER}/License.txt"] = b"tampered"
            with self.assertRaises(ValueError):
                p.driver_files(zip_bytes(files.items()))

    def test_arm64_rejects_x64_driver(self):
        with tempfile.TemporaryDirectory(prefix="zzdesk-privacy-test-") as tmp:
            root = Path(tmp)
            dll = fake_pe("arm64", True)
            license_bytes = b"fixture license"
            (root/p.HELPER).write_bytes(dll)
            (root/p.NOTICE).parent.mkdir()
            (root/p.NOTICE).write_bytes(license_bytes)
            with patch.object(p, "LICENSE_HASH", p.sha(license_bytes)):
                self.assertEqual(p.check_payload(root, "arm64", p.sha(dll), catalog=False), "arm64")
                (root/p.DRIVER).mkdir()
                with self.assertRaises(ValueError):
                    p.check_payload(root, "arm64", p.sha(dll), catalog=False)

    def test_reject_unexpected_driver_directory(self):
        with tempfile.TemporaryDirectory(prefix="zzdesk-privacy-test-") as tmp:
            root = Path(tmp)
            dll = fake_pe("x64", True)
            license_bytes = b"fixture license"
            (root/p.HELPER).write_bytes(dll)
            (root/p.NOTICE).parent.mkdir()
            (root/p.NOTICE).write_bytes(license_bytes)
            (root/p.DRIVER).mkdir()
            # Unknown directories are rejected without traversing their contents.
            (root/p.DRIVER/"unknown").mkdir()
            with patch.object(p, "LICENSE_HASH", p.sha(license_bytes)):
                with self.assertRaises(ValueError):
                    p.check_payload(root, "x64", p.sha(dll), catalog=False)


if __name__ == "__main__":
    unittest.main()
