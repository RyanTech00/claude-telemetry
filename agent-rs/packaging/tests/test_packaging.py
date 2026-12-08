"""Tests for the wheel builder and the shim. Standard library only:

    python -m unittest discover -s agent-rs/packaging/tests -v
"""

import ast
import os
import stat
import sys
import tempfile
import unittest
import zipfile

PACKAGING = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SHIM_ROOT = os.path.join(PACKAGING, "shim")
sys.path.insert(0, PACKAGING)
sys.path.insert(0, SHIM_ROOT)

import build_wheel  # noqa: E402
from claude_telemetry import daemon  # noqa: E402


class WheelTests(unittest.TestCase):
    def build(self, target):
        tmp = tempfile.mkdtemp()
        bin_dir = os.path.join(tmp, "bin")
        os.makedirs(bin_dir)
        for name in build_wheel.TARGETS[target][2]:
            with open(os.path.join(bin_dir, name), "wb") as f:
                f.write(b"fake " + name.encode())
        return build_wheel.build(target, bin_dir, os.path.join(tmp, "dist"), "1.2.3")

    def test_every_target(self):
        for target, (plat, _, binaries) in build_wheel.TARGETS.items():
            with self.subTest(target=target):
                path = self.build(target)
                self.assertEqual(os.path.basename(path), "cc_telemetry-1.2.3-py3-none-%s.whl" % plat)
                with zipfile.ZipFile(path) as zf:
                    names = zf.namelist()
                    for b in binaries:
                        info = zf.getinfo("cc_telemetry-1.2.3.data/scripts/" + b)
                        self.assertTrue((info.external_attr >> 16) & stat.S_IXUSR, b + " is not executable")
                    meta = zf.read("cc_telemetry-1.2.3.dist-info/METADATA").decode()
                    wheel = zf.read("cc_telemetry-1.2.3.dist-info/WHEEL").decode()
                    init = zf.read("claude_telemetry/__init__.py").decode()
                self.assertIn("Requires-Python: >=3.8", meta)
                self.assertNotIn("Requires-Dist", meta)
                self.assertIn("Root-Is-Purelib: false", wheel)
                for p in plat.split("."):
                    self.assertIn("Tag: py3-none-" + p, wheel)
                self.assertIn('__version__ = "1.2.3"', init)
                for module in ("daemon", "hook_sync", "statusline", "mcp_server", "cli", "__main__", "_shim", "_migrate"):
                    self.assertIn("claude_telemetry/%s.py" % module, names)
                self.assertTrue(build_wheel.verify(path))

    def test_windows_has_windowless_binary(self):
        self.assertIn("cc-telemetryw.exe", build_wheel.TARGETS["x86_64-pc-windows-msvc"][2])
        self.assertIn("cc-telemetryw.exe", build_wheel.TARGETS["aarch64-pc-windows-msvc"][2])

    def test_reproducible(self):
        a, b = self.build("x86_64-apple-darwin"), self.build("x86_64-apple-darwin")
        with open(a, "rb") as fa, open(b, "rb") as fb:
            self.assertEqual(fa.read(), fb.read())

    def test_crate_version(self):
        self.assertRegex(build_wheel.crate_version(), r"^\d+\.\d+\.\d+")


class ShimTests(unittest.TestCase):
    def test_daemon_arguments(self):
        self.assertEqual(daemon.translate([]), ["daemon"])
        self.assertEqual(daemon.translate(["15"]), ["daemon", "--interval", "15"])
        self.assertEqual(daemon.translate(["5", "--verbose"]), ["daemon", "--interval", "5", "--verbose"])
        self.assertEqual(daemon.translate(["--verbose", "30"]), ["daemon", "--interval", "30", "--verbose"])
        self.assertEqual(daemon.translate(["--help"]), ["daemon", "--help"])

    def test_python_38_syntax(self):
        # Requires-Python is >=3.8: the shim must parse as 3.8 code.
        for name in os.listdir(os.path.join(SHIM_ROOT, "claude_telemetry")):
            if name.endswith(".py"):
                with open(os.path.join(SHIM_ROOT, "claude_telemetry", name), encoding="utf-8") as f:
                    ast.parse(f.read(), name, feature_version=(3, 8))

    def test_stdlib_only(self):
        allowed = {"os", "subprocess", "sys", "sysconfig", "time", "ctypes", "importlib"}
        for name in os.listdir(os.path.join(SHIM_ROOT, "claude_telemetry")):
            if not name.endswith(".py"):
                continue
            with open(os.path.join(SHIM_ROOT, "claude_telemetry", name), encoding="utf-8") as f:
                tree = ast.parse(f.read())
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    mods = [a.name.split(".")[0] for a in node.names]
                elif isinstance(node, ast.ImportFrom) and node.level == 0:
                    mods = [node.module.split(".")[0]]
                else:
                    continue
                for m in mods:
                    self.assertIn(m, allowed, "%s imports %s" % (name, m))


if __name__ == "__main__":
    unittest.main()
