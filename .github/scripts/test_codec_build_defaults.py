"""Offline regression tests for the feature selection used by local/CI packagers."""
import contextlib
import io
import pathlib
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import build


class CodecBuildDefaults(unittest.TestCase):
    def features(self, system, arch, *flags):
        with patch.object(build, 'windows', system == 'windows'), \
                patch.object(build, 'osx', system == 'macos'), \
                patch.object(build.platform, 'machine', return_value=arch), \
                patch.object(build, 'linux_packaging_branch', return_value='deb'), \
                contextlib.redirect_stdout(io.StringIO()):
            args = build.make_parser().parse_args(['--flutter', *flags])
            return set(build.get_features(args)) & {'hwcodec', 'vram'}

    def test_target_matrix(self):
        for system, arch, expected in (
            ('windows', 'AMD64', {'hwcodec', 'vram'}),
            ('windows', 'ARM64', {'hwcodec'}),
            ('linux', 'x86_64', {'hwcodec'}),
            ('linux', 'riscv64', set()),
            ('macos', 'arm64', {'hwcodec'}),
        ):
            with self.subTest(system=system, arch=arch):
                self.assertEqual(self.features(system, arch), expected)

    def test_software_only_and_texture_opt_out(self):
        self.assertEqual(self.features('windows', 'AMD64', '--no-hwcodec'), set())
        self.assertEqual(self.features('windows', 'AMD64', '--no-vram'), {'hwcodec'})

    def test_legacy_ci_flags(self):
        self.assertEqual(self.features('windows', 'AMD64', '--hwcodec', '--vram'),
                         {'hwcodec', 'vram'})


if __name__ == '__main__':
    unittest.main()
